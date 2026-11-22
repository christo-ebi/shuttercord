package dev.chris.xt200companion.link

import android.content.Context
import android.net.ConnectivityManager
import android.net.MacAddress
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiInfo
import android.net.wifi.WifiManager
import android.net.wifi.WifiNetworkSpecifier
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import dev.chris.xt200companion.data.Diagnostics
import dev.chris.xt200companion.core.CameraNetwork
import dev.chris.xt200companion.core.JoinedNetworkFfi
import dev.chris.xt200companion.core.PlatformException
import dev.chris.xt200companion.core.WifiJoinerFfi
import java.io.IOException
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine

/**
 * Whether this phone's Wi-Fi can stay on its normal network (home Wi-Fi) while
 * also joined to the camera. Needs hardware that can be on two networks at once;
 * without it Android drops home Wi-Fi for as long as the camera is joined, and
 * the rest of the phone uses mobile data. Null if the phone won't say.
 */
fun staysOnHomeWifi(context: Context): Boolean? =
    runCatching {
        context.getSystemService(WifiManager::class.java)?.isStaConcurrencyForLocalOnlyConnectionsSupported
    }.getOrNull()

/**
 * Joins the camera's access point as a local-only network. The phone keeps its
 * normal connection (mobile data or home Wi-Fi) for everything else; only the
 * core's sockets to the camera are bound to this network.
 *
 * Once the camera's access point (BSSID) is known, the request names it exactly;
 * with a companion-device link to it ([CameraWifiAccess]) Android then joins
 * without its "Connect to device" dialog.
 */
class AndroidWifiJoiner(private val context: Context, private val access: CameraWifiAccess) : WifiJoinerFfi {
    private val cm = context.getSystemService(ConnectivityManager::class.java)

    override suspend fun join(ssid: String): CameraNetwork {
        Diagnostics.info(
            "wifi",
            "home Wi-Fi " + when (staysOnHomeWifi(context)) {
                true -> "stays connected"
                false -> "drops while joined (no dual Wi-Fi)"
                null -> "unknown"
            },
        )
        val bssid = access.bssid(ssid)
        if (bssid != null) {
            val linked = access.isLinked(ssid)
            Diagnostics.info(
                "wifi",
                "requesting the camera's access point $bssid · " +
                    if (linked) "linked, Android shouldn't ask" else "not linked, Android may ask",
            )
            try {
                return request(ssid, bssid, if (linked) LINKED_TIMEOUT_MS else JOIN_TIMEOUT_MS)
            } catch (_: TimedOut) {
                // The camera may have moved to another access point: ask by name instead.
                Diagnostics.warn("wifi", "access point $bssid not found; trying by name")
                access.forgetBssid(ssid)
            }
        }
        Diagnostics.info("wifi", "requesting the camera's network by name")
        return request(ssid, null, JOIN_TIMEOUT_MS)
    }

    /**
     * One network request. Throws [TimedOut] if a request for [bssid] found
     * nothing in [timeoutMs] (not when the user declined).
     */
    private suspend fun request(ssid: String, bssid: MacAddress?, timeoutMs: Int): CameraNetwork =
        suspendCancellableCoroutine { cont ->
            val specifier = WifiNetworkSpecifier.Builder().setSsid(ssid)
                .apply { if (bssid != null) setBssid(bssid) }
                .build()
            val request = NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .setNetworkSpecifier(specifier)
                .build()
            val answered = AtomicBoolean(false)
            val learned = AtomicBoolean(false)
            val started = SystemClock.elapsedRealtime()
            lateinit var joined: Joined
            // Location info: without it Android hides the access point's BSSID.
            val callback = object : ConnectivityManager.NetworkCallback(FLAG_INCLUDE_LOCATION_INFO) {
                override fun onAvailable(network: Network) {
                    Diagnostics.info("wifi", "joined the camera's network")
                    if (answered.compareAndSet(false, true)) {
                        joined.network = network
                        cont.resume(CameraNetwork(joined))
                    }
                }

                override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                    if (!learned.compareAndSet(false, true)) return
                    val mac = (caps.transportInfo as? WifiInfo)?.bssid
                        ?.takeIf { it != HIDDEN_BSSID }
                        ?.let { runCatching { MacAddress.fromString(it) }.getOrNull() }
                    if (mac != null) {
                        access.rememberBssid(ssid, mac)
                    } else {
                        Diagnostics.info("wifi", "access point address hidden (no location permission?)")
                    }
                }

                override fun onUnavailable() {
                    val waited = SystemClock.elapsedRealtime() - started
                    Diagnostics.warn(
                        "wifi",
                        "camera network unavailable after ${waited / 1000} s (timed out, declined or out of range)",
                    )
                    if (answered.compareAndSet(false, true)) {
                        joined.release()
                        cont.resumeWithException(
                            if (bssid != null && waited >= timeoutMs - TIMEOUT_SLACK_MS) {
                                TimedOut()
                            } else {
                                PlatformException.Wifi(
                                    "Couldn't join the camera's Wi-Fi ($ssid). Keep the camera nearby, and allow the " +
                                        "connection if the phone asks.",
                                )
                            },
                        )
                    }
                }

                override fun onLost(network: Network) {
                    Diagnostics.info("wifi", "camera network lost")
                    joined.lost = true
                }
            }
            joined = Joined(cm, ssid, callback)
            try {
                cm.requestNetwork(request, callback, timeoutMs)
            } catch (e: SecurityException) {
                answered.set(true)
                cont.resumeWithException(PlatformException.PermissionDenied("The app may not change Wi-Fi networks."))
                return@suspendCancellableCoroutine
            } catch (e: RuntimeException) {
                answered.set(true)
                cont.resumeWithException(PlatformException.Wifi("The phone refused to join the camera's Wi-Fi: ${e.message}"))
                return@suspendCancellableCoroutine
            }
            cont.invokeOnCancellation {
                // Cancelled before (or as) the network came up: leave it.
                if (answered.compareAndSet(false, true)) joined.release()
            }
        }

    /** A request for one access point found nothing in time. */
    private class TimedOut : Exception()

    private companion object {
        /** Includes the time the user takes to approve the system dialog. */
        const val JOIN_TIMEOUT_MS = 60_000

        /** Linked access point: no dialog, only the camera starting its Wi-Fi. */
        const val LINKED_TIMEOUT_MS = 30_000

        /** onUnavailable this close to the timeout counts as a timeout, not a decline. */
        const val TIMEOUT_SLACK_MS = 2_000

        /** What Android reports instead of the BSSID without location access. */
        const val HIDDEN_BSSID = "02:00:00:00:00:00"
    }
}

/** The joined camera network; sockets are pinned to it with [bindSocket]. */
private class Joined(
    private val cm: ConnectivityManager,
    private val ssid: String,
    private val callback: ConnectivityManager.NetworkCallback,
) : JoinedNetworkFfi {
    @Volatile var network: Network? = null
    @Volatile var lost = false
    private val released = AtomicBoolean(false)

    override fun bindSocket(fd: Int) {
        val net = network?.takeIf { !lost }
            ?: throw PlatformException.Wifi("The camera's Wi-Fi went away.")
        try {
            // fromFd dups the descriptor: Rust keeps its own, we close the dup.
            ParcelFileDescriptor.fromFd(fd).use { net.bindSocket(it.fileDescriptor) }
        } catch (e: IOException) {
            throw PlatformException.Wifi("Couldn't use the camera's Wi-Fi: ${e.message}")
        }
    }

    override fun describe(): String = "$ssid ($network)"

    override fun release() {
        if (released.compareAndSet(false, true)) runCatching { cm.unregisterNetworkCallback(callback) }
    }
}

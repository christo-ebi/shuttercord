package dev.chris.xt200companion.link

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiManager
import android.net.wifi.WifiNetworkSpecifier
import android.os.ParcelFileDescriptor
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
 */
class AndroidWifiJoiner(private val context: Context) : WifiJoinerFfi {
    private val cm = context.getSystemService(ConnectivityManager::class.java)

    override suspend fun join(ssid: String): CameraNetwork = suspendCancellableCoroutine { cont ->
        val request = NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .setNetworkSpecifier(WifiNetworkSpecifier.Builder().setSsid(ssid).build())
            .build()
        val answered = AtomicBoolean(false)
        lateinit var joined: Joined
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                Diagnostics.info("wifi", "joined the camera's network")
                if (answered.compareAndSet(false, true)) {
                    joined.network = network
                    cont.resume(CameraNetwork(joined))
                }
            }

            override fun onUnavailable() {
                Diagnostics.warn("wifi", "camera network unavailable (timed out, declined or out of range)")
                if (answered.compareAndSet(false, true)) {
                    joined.release()
                    cont.resumeWithException(
                        PlatformException.Wifi(
                            "Couldn't join the camera's Wi-Fi ($ssid). Keep the camera nearby, and allow the " +
                                "connection if the phone asks.",
                        ),
                    )
                }
            }

            override fun onLost(network: Network) {
                Diagnostics.info("wifi", "camera network lost")
                joined.lost = true
            }
        }
        joined = Joined(cm, ssid, callback)
        Diagnostics.info(
            "wifi",
            "requesting the camera's network · home Wi-Fi " + when (staysOnHomeWifi(context)) {
                true -> "stays connected"
                false -> "drops while joined (no dual Wi-Fi)"
                null -> "unknown"
            },
        )
        try {
            cm.requestNetwork(request, callback, JOIN_TIMEOUT_MS)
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

    private companion object {
        /** Includes the time the user takes to approve the system dialog. */
        const val JOIN_TIMEOUT_MS = 60_000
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

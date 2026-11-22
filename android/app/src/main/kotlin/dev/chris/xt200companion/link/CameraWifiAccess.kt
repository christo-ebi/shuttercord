package dev.chris.xt200companion.link

import android.companion.AssociationInfo
import android.companion.AssociationRequest
import android.companion.CompanionDeviceManager
import android.companion.WifiDeviceFilter
import android.content.Context
import android.content.IntentSender
import android.content.pm.PackageManager
import android.net.MacAddress
import androidx.core.content.edit
import dev.chris.xt200companion.data.Diagnostics
import java.util.regex.Pattern
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Lets the phone join the camera's Wi-Fi without Android's "Connect to device"
 * dialog. Android skips that dialog when a request names one access point (exact
 * SSID and BSSID) and the app has a companion-device link to that BSSID. So this
 * remembers the BSSID of each camera network the app has joined, and links the
 * camera's access point to the app once (a system dialog, started from an activity).
 */
class CameraWifiAccess(private val context: Context) {
    private val prefs = context.getSharedPreferences("camera_wifi", Context.MODE_PRIVATE)

    private val cdm: CompanionDeviceManager? =
        if (context.packageManager.hasSystemFeature(PackageManager.FEATURE_COMPANION_DEVICE_SETUP)) {
            context.getSystemService(CompanionDeviceManager::class.java)
        } else {
            null
        }

    /** Whether this phone can link the camera's access point at all. */
    val supported: Boolean get() = cdm != null

    private val _linked = MutableStateFlow(emptySet<String>())

    /** SSIDs whose current access point is linked: Android joins them without asking. */
    val linked: StateFlow<Set<String>> = _linked.asStateFlow()

    init {
        refresh()
    }

    /** The access point last joined for [ssid], if known. */
    fun bssid(ssid: String): MacAddress? =
        prefs.getString(BSSID + ssid, null)?.let { runCatching { MacAddress.fromString(it) }.getOrNull() }

    /** Remember [bssid] as [ssid]'s access point (after a join, or a new link). */
    fun rememberBssid(ssid: String, bssid: MacAddress) {
        if (bssid == bssid(ssid)) return
        prefs.edit { putString(BSSID + ssid, bssid.toString()) }
        Diagnostics.info("wifi", "remembered the camera's access point $bssid")
        refresh()
    }

    /** Forget [ssid]'s access point (it no longer answers); the next join asks by name. */
    fun forgetBssid(ssid: String) {
        if (bssid(ssid) == null) return
        prefs.edit { remove(BSSID + ssid) }
        Diagnostics.info("wifi", "forgot the camera's access point")
        refresh()
    }

    /** Whether [ssid]'s known access point is linked to the app. */
    fun isLinked(ssid: String): Boolean {
        val b = bssid(ssid) ?: return false
        return associations().any { it.deviceMacAddress == b }
    }

    /** Offer the link once per camera network, after its first connection. */
    fun shouldOffer(ssid: String): Boolean = supported && !prefs.getBoolean(OFFERED + ssid, false) && !isLinked(ssid)

    fun offered(ssid: String) = prefs.edit { putBoolean(OFFERED + ssid, true) }

    /** Re-read the links (the user can remove them in the phone's settings). */
    fun refresh() {
        _linked.value = prefs.all.keys.filter { it.startsWith(BSSID) }.map { it.removePrefix(BSSID) }.filter(::isLinked).toSet()
    }

    private fun associations(): List<AssociationInfo> = runCatching { cdm?.myAssociations }.getOrNull().orEmpty()

    /**
     * Ask Android to link [ssid]'s access point to the app. [launch] starts the
     * system dialog from the activity; declining it changes nothing.
     */
    fun link(ssid: String, launch: (IntentSender) -> Unit) {
        val cdm = cdm ?: return
        val known = bssid(ssid)
        val filter = WifiDeviceFilter.Builder()
            .setNamePattern(Pattern.compile(Pattern.quote(ssid)))
            .apply { if (known != null) setBssid(known) }
            .build()
        val request = AssociationRequest.Builder().addDeviceFilter(filter).setSingleDevice(true).build()
        Diagnostics.info("wifi", "asking Android to link the camera's access point" + (known?.let { " $it" } ?: " (BSSID not known yet)"))
        runCatching {
            cdm.associate(
                request,
                context.mainExecutor,
                object : CompanionDeviceManager.Callback() {
                    override fun onAssociationPending(intentSender: IntentSender) {
                        Diagnostics.info("wifi", "showing Android's link dialog")
                        launch(intentSender)
                    }

                    override fun onAssociationCreated(info: AssociationInfo) {
                        val mac = info.deviceMacAddress
                        Diagnostics.info("wifi", "linked the camera's access point ${mac ?: "(no address)"} (association ${info.id})")
                        // Links to the camera's earlier access points are no use any more.
                        associations().filter { it.id != info.id }.forEach { unlinkOne(it) }
                        if (mac != null) rememberBssid(ssid, mac)
                        refresh()
                    }

                    override fun onFailure(error: CharSequence?) {
                        Diagnostics.warn("wifi", "no link to the camera's access point: ${error ?: "declined"}")
                        refresh()
                    }
                },
            )
        }.onFailure { Diagnostics.warn("wifi", "couldn't ask for a link: ${it.message}") }
    }

    /** Remove the link for [ssid]: Android asks again before joining. */
    fun unlink(ssid: String) {
        val b = bssid(ssid)
        associations().filter { b == null || it.deviceMacAddress == b }.forEach { unlinkOne(it) }
        refresh()
    }

    /** Forget every camera network and link (the camera was forgotten). */
    fun forgetAll() {
        associations().forEach { unlinkOne(it) }
        prefs.edit { clear() }
        refresh()
    }

    private fun unlinkOne(info: AssociationInfo) {
        runCatching { cdm?.disassociate(info.id) }
            .onSuccess { Diagnostics.info("wifi", "removed the link to ${info.deviceMacAddress} (association ${info.id})") }
            .onFailure { Diagnostics.warn("wifi", "couldn't remove association ${info.id}: ${it.message}") }
    }

    private companion object {
        const val BSSID = "bssid:"
        const val OFFERED = "offered:"
    }
}

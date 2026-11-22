package dev.chris.xt200companion.link

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbConstants
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbManager
import android.os.ParcelFileDescriptor
import androidx.core.content.ContextCompat
import dev.chris.xt200companion.data.Diagnostics
import dev.chris.xt200companion.core.CameraException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlin.coroutines.resume

/** FUJIFILM's USB vendor ID. */
const val FUJIFILM_VENDOR_ID = 0x04CB

/** A FUJIFILM camera on the phone's USB port, as the camera's USB MODE presents it. */
sealed interface UsbCamera {
    data object None : UsbCamera

    /** USB WEBCAM mode: a video device, no files. */
    data class Webcam(val name: String) : UsbCamera

    /** USB CARD READER mode: files over PTP. */
    data class CardReader(val device: UsbDevice, val name: String) : UsbCamera
}

/** An open USB connection: hand [fd] to the core (it owns that copy), close [close] when done. */
class UsbLink(val fd: Int, val label: String, private val connection: UsbDeviceConnection) {
    fun close() = runCatching { connection.close() }.let { }
}

/**
 * Watches the USB port for a FUJIFILM camera and opens it. The camera's USB MODE
 * is set on the camera (SET UP → CONNECTION SETTING → USB MODE); the phone can only
 * see which one it is in.
 */
class AndroidUsb(private val context: Context) {
    private val manager = context.getSystemService(UsbManager::class.java)

    private val _camera = MutableStateFlow<UsbCamera>(UsbCamera.None)
    val camera: StateFlow<UsbCamera> = _camera.asStateFlow()

    init {
        ContextCompat.registerReceiver(
            context,
            object : BroadcastReceiver() {
                override fun onReceive(c: Context, i: Intent) = refresh()
            },
            IntentFilter().apply {
                addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
                addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
            },
            // System broadcasts; only the system can send them.
            ContextCompat.RECEIVER_EXPORTED,
        )
        refresh()
    }

    /** Look at what is plugged in now. */
    fun refresh() {
        val fuji = manager?.deviceList?.values?.firstOrNull { it.vendorId == FUJIFILM_VENDOR_ID }
        _camera.value = when {
            fuji == null -> UsbCamera.None
            fuji.has(UsbConstants.USB_CLASS_STILL_IMAGE) -> UsbCamera.CardReader(fuji, fuji.label())
            fuji.has(UsbConstants.USB_CLASS_VIDEO) -> UsbCamera.Webcam(fuji.label())
            else -> UsbCamera.None
        }
    }

    private fun UsbDevice.has(cls: Int) = (0 until interfaceCount).any { getInterface(it).interfaceClass == cls }

    private fun UsbDevice.label(): String =
        listOfNotNull(manufacturerName, productName).joinToString(" ").ifBlank { "FUJIFILM camera" }

    /** Ask for permission if needed, then open [device]. */
    suspend fun open(device: UsbDevice): UsbLink {
        val m = manager ?: throw CameraException.Failed("This phone has no USB host support.")
        if (!m.hasPermission(device) && !requestPermission(m, device)) {
            throw CameraException.Failed("Allow the app to use the camera on USB to import over the cable.")
        }
        Diagnostics.info("usb", "opening ${device.label()} (${device.vendorId}:${device.productId}, ${device.interfaceCount} interfaces)")
        val connection = m.openDevice(device)
            ?: throw CameraException.Disconnected("Couldn't open the camera on USB. Unplug it and plug it in again.")
        // The core gets its own copy of the descriptor; the connection keeps the original.
        val fd = ParcelFileDescriptor.fromFd(connection.fileDescriptor).detachFd()
        return UsbLink(fd, device.label(), connection)
    }

    private suspend fun requestPermission(m: UsbManager, device: UsbDevice): Boolean =
        suspendCancellableCoroutine { cont ->
            val receiver = object : BroadcastReceiver() {
                override fun onReceive(c: Context, i: Intent) {
                    runCatching { context.unregisterReceiver(this) }
                    if (cont.isActive) cont.resume(i.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false))
                }
            }
            ContextCompat.registerReceiver(context, receiver, IntentFilter(ACTION_PERMISSION), ContextCompat.RECEIVER_NOT_EXPORTED)
            cont.invokeOnCancellation { runCatching { context.unregisterReceiver(receiver) } }
            val intent = Intent(ACTION_PERMISSION).setPackage(context.packageName)
            // Mutable: the system adds the device and the answer to it.
            val pending = PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            m.requestPermission(device, pending)
        }

    private companion object {
        const val ACTION_PERMISSION = "dev.chris.xt200companion.USB_PERMISSION"
    }
}

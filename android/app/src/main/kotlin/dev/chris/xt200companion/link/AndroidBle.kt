package dev.chris.xt200companion.link

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothStatusCodes
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.pm.PackageManager
import android.util.Log
import dev.chris.xt200companion.data.Diagnostics
import dev.chris.xt200companion.core.BleConnection
import dev.chris.xt200companion.core.BleCentralFfi
import dev.chris.xt200companion.core.BleDevice
import dev.chris.xt200companion.core.BleLinkFfi
import dev.chris.xt200companion.core.NotificationSink
import dev.chris.xt200companion.core.PlatformException
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull

private const val TAG = "AndroidBle"

/** FUJIFILM's Bluetooth SIG company identifier. */
private const val FUJIFILM_COMPANY_ID = 0x04D8

private val CCCD: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")

private fun Context.has(permission: String) =
    checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

/** The Bluetooth permissions pairing and connecting need (Android 12+: no location). */
val BLUETOOTH_PERMISSIONS = arrayOf(
    Manifest.permission.BLUETOOTH_SCAN,
    Manifest.permission.BLUETOOTH_CONNECT,
    Manifest.permission.NEARBY_WIFI_DEVICES,
)

fun Context.hasBluetoothPermissions() = BLUETOOTH_PERMISSIONS.all { has(it) }

/**
 * The phone's Bluetooth adapter for the core: scans for FUJIFILM cameras and opens
 * GATT connections. Everything that can fail throws a [PlatformException] whose
 * reason the app can show as-is.
 */
@SuppressLint("MissingPermission") // checked in requirePermissions()
class AndroidBleCentral(private val context: Context) : BleCentralFfi {
    private val manager = context.getSystemService(BluetoothManager::class.java)

    private fun requirePermissions() {
        if (!context.hasBluetoothPermissions()) {
            throw PlatformException.PermissionDenied(
                "The app needs the Nearby devices permission to find and talk to the camera.",
            )
        }
    }

    private fun adapter() = manager?.adapter?.takeIf { it.isEnabled }
        ?: throw PlatformException.BluetoothOff("Bluetooth is off. Turn it on and try again.")

    override suspend fun scan(durationMs: ULong): List<BleDevice> {
        requirePermissions()
        val scanner = adapter().bluetoothLeScanner
            ?: throw PlatformException.BluetoothOff("Bluetooth is off. Turn it on and try again.")
        val found = ConcurrentHashMap<String, BleDevice>()
        val failed = CompletableDeferred<Int>()
        val callback = object : ScanCallback() {
            override fun onScanResult(callbackType: Int, result: ScanResult) {
                val data = result.scanRecord?.getManufacturerSpecificData(FUJIFILM_COMPANY_ID) ?: return
                found[result.device.address] = BleDevice(
                    address = result.device.address,
                    name = result.scanRecord?.deviceName ?: result.device.name,
                    rssi = result.rssi.toShort(),
                    fujifilmData = data,
                )
            }

            override fun onBatchScanResults(results: MutableList<ScanResult>) = results.forEach { onScanResult(0, it) }

            override fun onScanFailed(errorCode: Int) {
                failed.complete(errorCode)
            }
        }
        val filter = ScanFilter.Builder().setManufacturerData(FUJIFILM_COMPANY_ID, ByteArray(0)).build()
        val settings = ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build()
        try {
            scanner.startScan(listOf(filter), settings, callback)
            val error = withTimeoutOrNull(durationMs.toLong()) { failed.await() }
            if (error != null) {
                throw PlatformException.Failed("Bluetooth scanning failed (error $error). Try turning Bluetooth off and on.")
            }
        } catch (e: SecurityException) {
            throw PlatformException.PermissionDenied("The app needs the Nearby devices permission to scan for the camera.")
        } finally {
            runCatching { scanner.stopScan(callback) }
        }
        return found.values.toList()
    }

    /**
     * Wait until the camera at [address] advertises (it stops answering while its
     * screen sleeps, and advertises again when woken). Returns false if scanning
     * isn't possible; runs until it is seen or the caller gives up.
     */
    suspend fun awaitAdvertising(address: String): Boolean {
        if (!context.hasBluetoothPermissions()) return false
        val scanner = manager?.adapter?.takeIf { it.isEnabled }?.bluetoothLeScanner ?: return false
        val seen = CompletableDeferred<Boolean>()
        val callback = object : ScanCallback() {
            override fun onScanResult(callbackType: Int, result: ScanResult) {
                seen.complete(true)
            }

            override fun onBatchScanResults(results: MutableList<ScanResult>) {
                if (results.isNotEmpty()) seen.complete(true)
            }

            override fun onScanFailed(errorCode: Int) {
                seen.complete(false)
            }
        }
        val filter = ScanFilter.Builder().setDeviceAddress(address.uppercase()).build()
        val settings = ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_BALANCED).build()
        return try {
            scanner.startScan(listOf(filter), settings, callback)
            seen.await()
        } catch (e: SecurityException) {
            false
        } catch (e: IllegalArgumentException) {
            false
        } finally {
            runCatching { scanner.stopScan(callback) }
        }
    }

    override suspend fun connect(address: String): BleConnection {
        requirePermissions()
        val device = try {
            adapter().getRemoteDevice(address.uppercase())
        } catch (e: IllegalArgumentException) {
            throw PlatformException.NotFound("$address is not a Bluetooth address.")
        }
        return BleConnection(GattLink.open(context, device))
    }
}

/**
 * One GATT connection. Android drops overlapping GATT requests, so every operation
 * takes [ops] and completes only when its callback arrives (or times out).
 */
@SuppressLint("MissingPermission")
class GattLink private constructor(private val device: BluetoothDevice) : BleLinkFfi {
    private lateinit var gatt: BluetoothGatt
    private val ops = Mutex()

    /** The operation in flight, completed by a callback: value bytes (reads) or empty. */
    @Volatile private var pending: CompletableDeferred<ByteArray>? = null
    @Volatile private var connected = CompletableDeferred<Int>()
    @Volatile private var discovered = CompletableDeferred<Int>()
    @Volatile private var closed = false
    private val sinks = ConcurrentHashMap<UUID, NotificationSink>()

    private val callback = object : BluetoothGattCallback() {
        override fun onConnectionStateChange(g: BluetoothGatt, status: Int, newState: Int) {
            Diagnostics.info("ble", "connection state $newState, status $status")
            if (newState == BluetoothProfile.STATE_CONNECTED && status == BluetoothGatt.GATT_SUCCESS) {
                connected.complete(status)
            } else if (newState == BluetoothProfile.STATE_DISCONNECTED) {
                connected.complete(if (status == BluetoothGatt.GATT_SUCCESS) -1 else status)
                discovered.complete(-1)
                lost("The camera's Bluetooth connection dropped.")
            }
        }

        override fun onServicesDiscovered(g: BluetoothGatt, status: Int) {
            discovered.complete(status)
        }

        override fun onMtuChanged(g: BluetoothGatt, mtu: Int, status: Int) {
            Diagnostics.info("ble", "MTU $mtu (status $status)")
            pending?.complete(ByteArray(0))
        }

        override fun onCharacteristicRead(g: BluetoothGatt, c: BluetoothGattCharacteristic, value: ByteArray, status: Int) {
            finish(status, value, "read ${c.uuid}")
        }

        override fun onCharacteristicWrite(g: BluetoothGatt, c: BluetoothGattCharacteristic, status: Int) {
            finish(status, ByteArray(0), "write ${c.uuid}")
        }

        override fun onDescriptorWrite(g: BluetoothGatt, d: BluetoothGattDescriptor, status: Int) {
            finish(status, ByteArray(0), "subscribe ${d.characteristic.uuid}")
        }

        override fun onCharacteristicChanged(g: BluetoothGatt, c: BluetoothGattCharacteristic, value: ByteArray) {
            val sink = sinks[c.uuid] ?: return
            if (!sink.push(value)) {
                // Rust stopped listening; keep the link, just stop forwarding.
                sinks.remove(c.uuid)
                sink.end()
            }
        }
    }

    private fun finish(status: Int, value: ByteArray, what: String) {
        val p = pending ?: return
        if (status == BluetoothGatt.GATT_SUCCESS) {
            p.complete(value)
        } else {
            Diagnostics.warn("ble", "$what failed: ATT status 0x${status.toString(16)}")
            p.completeExceptionally(PlatformException.Failed("The camera refused a Bluetooth $what (ATT error 0x${status.toString(16)})."))
        }
    }

    private fun lost(reason: String) {
        if (!closed) Diagnostics.info("ble", "link lost: $reason")
        closed = true
        pending?.completeExceptionally(PlatformException.Disconnected(reason))
        sinks.values.forEach { it.end() }
        sinks.clear()
    }

    /** Run one GATT operation: [start] issues it; the matching callback completes it. */
    private suspend fun op(what: String, timeoutMs: Long = OP_TIMEOUT_MS, start: () -> Boolean): ByteArray = ops.withLock {
        if (closed) throw PlatformException.Disconnected("The camera's Bluetooth connection is closed.")
        val p = CompletableDeferred<ByteArray>()
        pending = p
        try {
            val started = try {
                start()
            } catch (e: SecurityException) {
                throw PlatformException.PermissionDenied("The app lost the Nearby devices permission.")
            }
            if (!started) throw PlatformException.Failed("The phone's Bluetooth would not $what. Try again.")
            withTimeoutOrNull(timeoutMs) { p.await() }
                ?: run {
                    Diagnostics.warn("ble", "$what timed out after $timeoutMs ms")
                    throw PlatformException.Timeout("The camera did not answer over Bluetooth ($what).")
                }
        } finally {
            pending = null
        }
    }

    private fun characteristic(uuid: String): BluetoothGattCharacteristic {
        val id = UUID.fromString(uuid)
        return gatt.services.firstNotNullOfOrNull { it.getCharacteristic(id) }
            ?: throw PlatformException.NotFound("The camera has no Bluetooth characteristic $uuid.")
    }

    override suspend fun read(uuid: String): ByteArray {
        val c = characteristic(uuid)
        return op("read") { gatt.readCharacteristic(c) }
    }

    override suspend fun write(uuid: String, data: ByteArray, withResponse: Boolean) {
        val c = characteristic(uuid)
        val type = if (withResponse) {
            BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT
        } else {
            BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE
        }
        op("write") { gatt.writeCharacteristic(c, data, type) == BluetoothStatusCodes.SUCCESS }
    }

    override suspend fun subscribe(uuid: String, sink: NotificationSink) {
        val c = characteristic(uuid)
        val cccd = c.getDescriptor(CCCD)
            ?: throw PlatformException.NotFound("The camera's characteristic $uuid can't notify.")
        val value = if (c.properties and BluetoothGattCharacteristic.PROPERTY_INDICATE != 0 &&
            c.properties and BluetoothGattCharacteristic.PROPERTY_NOTIFY == 0
        ) {
            BluetoothGattDescriptor.ENABLE_INDICATION_VALUE
        } else {
            BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
        }
        // Register the sink first: the camera may notify as soon as the CCCD is written.
        sinks.put(c.uuid, sink)?.end()
        try {
            op("subscribe") {
                gatt.setCharacteristicNotification(c, true) &&
                    gatt.writeDescriptor(cccd, value) == BluetoothStatusCodes.SUCCESS
            }
        } catch (e: Exception) {
            sinks.remove(c.uuid)
            sink.end()
            throw e
        }
    }

    override suspend fun disconnect() {
        if (!::gatt.isInitialized) return
        closed = true
        runCatching { gatt.disconnect() }
        runCatching { gatt.close() }
        lost("Disconnected.")
    }

    override fun describe(): String = "${runCatching { device.name }.getOrNull() ?: "camera"} (${device.address})"

    private suspend fun connectOnce(context: Context): Int {
        connected = CompletableDeferred()
        discovered = CompletableDeferred()
        closed = false
        gatt = device.connectGatt(context, false, callback, BluetoothDevice.TRANSPORT_LE)
            ?: throw PlatformException.Failed("The phone's Bluetooth could not start a connection.")
        val status = withTimeoutOrNull(CONNECT_TIMEOUT_MS) { connected.await() }
        if (status != BluetoothGatt.GATT_SUCCESS) {
            runCatching { gatt.close() }
            return status ?: -2
        }
        // Larger packets: fewer round trips. Failure is harmless.
        runCatching { op("change MTU", 3_000) { gatt.requestMtu(185) } }
        if (!gatt.discoverServices()) return -3
        val found = withTimeoutOrNull(CONNECT_TIMEOUT_MS) { discovered.await() }
        if (found != BluetoothGatt.GATT_SUCCESS) {
            runCatching { gatt.close() }
            return found ?: -2
        }
        return BluetoothGatt.GATT_SUCCESS
    }

    companion object {
        private const val OP_TIMEOUT_MS = 10_000L
        private const val CONNECT_TIMEOUT_MS = 15_000L

        /** Connect and discover services. Retries Android's spurious error 133 (GATT_ERROR). */
        suspend fun open(context: Context, device: BluetoothDevice): GattLink {
            val link = GattLink(device)
            var status = 0
            for (attempt in 1..3) {
                status = try {
                    link.connectOnce(context)
                } catch (e: SecurityException) {
                    throw PlatformException.PermissionDenied("The app needs the Nearby devices permission to connect to the camera.")
                }
                if (status == BluetoothGatt.GATT_SUCCESS) return link
                Log.w(TAG, "GATT connect attempt $attempt failed: $status")
                Diagnostics.warn("ble", "GATT connect attempt $attempt failed: status $status")
                delay(600L * attempt)
            }
            throw when (status) {
                -2 -> PlatformException.Timeout("The camera didn't answer over Bluetooth. Is it on and nearby?")
                else -> PlatformException.Failed("Couldn't connect to the camera over Bluetooth (error $status). Try again.")
            }
        }
    }
}

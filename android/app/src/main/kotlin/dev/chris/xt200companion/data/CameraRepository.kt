package dev.chris.xt200companion.data

import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.withTimeoutOrNull
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.location.LocationManager
import android.text.format.DateFormat
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.os.SystemClock
import android.os.Build
import android.util.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.core.content.ContextCompat
import androidx.core.content.edit
import dev.chris.xt200companion.core.Camera
import dev.chris.xt200companion.core.CameraException
import dev.chris.xt200companion.core.CameraInfo
import dev.chris.xt200companion.core.CompanionCore
import dev.chris.xt200companion.core.ImportCancel
import dev.chris.xt200companion.core.LocationFeed
import dev.chris.xt200companion.core.ShareEvent
import dev.chris.xt200companion.core.ShareListener
import dev.chris.xt200companion.core.PhotoInfo
import dev.chris.xt200companion.core.PhotoKind
import dev.chris.xt200companion.core.ShutterAction
import dev.chris.xt200companion.core.SavedCamera
import dev.chris.xt200companion.link.AndroidBleCentral
import dev.chris.xt200companion.link.AndroidUsb
import dev.chris.xt200companion.link.AndroidWifiJoiner
import dev.chris.xt200companion.link.CameraWifiAccess
import dev.chris.xt200companion.link.UsbCamera
import dev.chris.xt200companion.link.UsbLink
import dev.chris.xt200companion.core.ImportSinkFfi
import dev.chris.xt200companion.core.openSimulatedUsbCamera
import dev.chris.xt200companion.core.openUsbCamera
import android.graphics.Bitmap
import android.net.Uri
import com.materialkolor.quantize.QuantizerCelebi
import com.materialkolor.score.Score
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter
import dev.chris.xt200companion.link.PhoneLocation
import dev.chris.xt200companion.link.hasLocationPermission
import dev.chris.xt200companion.link.toGeo
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.yield
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.flow.getAndUpdate
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import dev.chris.xt200companion.core.ConnectionState as CoreState

/** The UI-ready sentence every camera error carries (capitalised, with a full stop). */
val CameraException.sentence: String
    get() = asSentence(reason())

private fun asSentence(text: String): String {
    val t = text.trim().replaceFirstChar { it.uppercase() }
    return if (t.isEmpty() || t.last() in ".!?…") t else "$t."
}

private fun CameraException.reason(): String = when (this) {
    is CameraException.Disconnected -> reason
    is CameraException.Refused -> reason
    is CameraException.Blocked -> reason
    is CameraException.Failed -> reason
    is CameraException.NotPaired -> reason
    is CameraException.Bluetooth -> reason
    is CameraException.Wifi -> reason
    is CameraException.Cancelled -> reason
}

/** The Wi-Fi link to the camera's gallery. The UI renders this and nothing else. */
sealed interface ConnectionState {
    data object Idle : ConnectionState

    /** [awaitingOk]: the camera may be asking the user to allow the connection. */
    data class Connecting(val step: String, val awaitingOk: Boolean = false) : ConnectionState
    /** [usb]: over the cable (USB CARD READER) rather than the camera's Wi-Fi. */
    data class Connected(val info: CameraInfo, val photoCount: Int, val usb: Boolean = false) : ConnectionState
    data class Failed(val message: String) : ConnectionState
}

/** What the ongoing notification says while the app holds a link to the camera. */
data class LinkStatus(
    val title: String,
    val text: String,
    /** 0..1 while importing. */
    val progress: Float? = null,
    val importing: Boolean = false,
    /** Only location sharing holds the link: offer "Stop sharing". */
    val sharingOnly: Boolean = false,
    /** Location sharing is on: the service must be allowed to read the location in the background. */
    val withLocation: Boolean = false,
    /** Only the Quick Settings shutter holds the link: offer "Stop". */
    val shutterOnly: Boolean = false,
    /** The self-timer or interval shooting runs: offer "Stop timer". */
    val timer: Boolean = false,
)

/** What a tap on the Quick Settings shutter tile did. */
enum class TileShot {
    /** Pressed and released. */
    Taken,
    /** No camera paired. */
    NotPaired,
    /** The camera is connected over Wi-Fi or USB, which holds its Bluetooth. */
    Busy,
    /** The Bluetooth link didn't come up in time (camera off or asleep). */
    NoAnswer,
}

sealed interface PairingState {
    /** Showing the instructions. */
    data object Ready : PairingState
    data class Searching(val step: String) : PairingState
    data class Paired(val camera: SavedCamera) : PairingState
    data class Failed(val message: String) : PairingState
}

/**
 * The single owner of the camera link. Lives as long as the process, not a screen,
 * so rotation, navigation or backgrounding never drop a connection mid-transfer.
 *
 * Talks to one [CompanionCore]: the phone's (Bluetooth and Wi-Fi) or the simulated
 * camera's, which keeps its pairings apart from real ones.
 */
class CameraRepository(
    private val context: Context,
    val settings: AppSettings,
    private val scope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate),
) {
    private val prefs = context.getSharedPreferences("app", Context.MODE_PRIVATE)

    private val simCore by lazy {
        CompanionCore.simulated(storeDir("simulator")).also { it.setClockOnConnect(_clockOnConnect.value) }
    }

    /** The phone's Bluetooth, for the core and for watching the camera wake. */
    private val bleCentral = AndroidBleCentral(context)

    /** The real camera's access point and its link to the app (joins without Android asking). */
    val wifiAccess = CameraWifiAccess(context)

    /** The real camera over the phone's Bluetooth and Wi-Fi; registers as the phone's model. */
    private val phoneCore: CompanionCore by lazy {
        CompanionCore(bleCentral, AndroidWifiJoiner(context, wifiAccess), storeDir("phone"), Build.MODEL)
            .also { it.setClockOnConnect(_clockOnConnect.value) }
    }

    // The camera's clock

    private val _clockOnConnect = MutableStateFlow(prefs.getBoolean(KEY_CLOCK_ON_CONNECT, true))

    /** Set the camera's clock every time the app connects (otherwise only when the camera asks). */
    val clockOnConnect: StateFlow<Boolean> = _clockOnConnect.asStateFlow()

    private val _clockSetAt = MutableStateFlow(prefs.getLong(KEY_CLOCK_SET_AT, 0L).takeIf { it > 0 })

    /** When this phone last set the camera's clock (epoch ms), if ever. */
    val clockSetAt: StateFlow<Long?> = _clockSetAt.asStateFlow()

    private val _syncingClock = MutableStateFlow(false)
    val syncingClock: StateFlow<Boolean> = _syncingClock.asStateFlow()

    fun setClockOnConnect(on: Boolean) {
        _clockOnConnect.value = on
        prefs.edit { putBoolean(KEY_CLOCK_ON_CONNECT, on) }
        simCore.setClockOnConnect(on)
        phoneCore.setClockOnConnect(on)
    }

    private fun clockWasSet() {
        val now = System.currentTimeMillis()
        _clockSetAt.value = now
        prefs.edit { putLong(KEY_CLOCK_SET_AT, now) }
    }

    private val _simulated = MutableStateFlow(prefs.getBoolean(KEY_SIMULATED, false))
    val simulated: StateFlow<Boolean> = _simulated.asStateFlow()

    /** Simulator only: the camera's Bluetooth refuses the next [n] connections (tests). */
    fun simulateBluetoothBusy(n: Int) {
        if (_simulated.value) simCore.simulateBluetoothBusy(n.toUInt())
    }

    /** Show a one-off message. */
    fun say(text: String) {
        _messages.tryEmit(text)
    }

    private val core: CompanionCore? get() = if (_simulated.value) simCore else phoneCore

    private val _saved = MutableStateFlow<SavedCamera?>(null)

    /** The paired camera, if any (the app keeps one). */
    val saved: StateFlow<SavedCamera?> = _saved.asStateFlow()

    private val _state = MutableStateFlow<ConnectionState>(ConnectionState.Idle)
    val state: StateFlow<ConnectionState> = _state.asStateFlow()

    private val _pairing = MutableStateFlow<PairingState>(PairingState.Ready)
    val pairing: StateFlow<PairingState> = _pairing.asStateFlow()

    private val _messages = MutableSharedFlow<String>(extraBufferCapacity = 4, onBufferOverflow = BufferOverflow.DROP_OLDEST)

    /** One-off messages for a snackbar. */
    val messages: SharedFlow<String> = _messages.asSharedFlow()

    private var camera: Camera? = null
    private var connectJob: Job? = null
    private var pairJob: Job? = null
    private var live: LiveSession? = null
    private val thumbs = LruCache<Int, ImageBitmap>(600)
    private val infos = LruCache<Int, PhotoInfo>(4000)
    private val turns = LruCache<Int, Int>(4000)
    /** Original JPEGs for zooming in: 3–8 MB each, so only the latest two. */
    private val originals = LruCache<Int, ByteArray>(2)
    /** Movie lengths in ms; -1 for a movie whose header gives none. */
    private val lengths = LruCache<Int, Long>(4000)

    init {
        refreshSaved()
    }

    private fun storeDir(name: String): String =
        File(context.filesDir, name).apply { mkdirs() }.path

    /** Loads or clears [saved]; one at a time, the newest wins. */
    private var savedJob: Job? = null

    private fun refreshSaved() {
        val c = core
        savedJob?.cancel()
        savedJob = scope.launch {
            _saved.value = c?.let { runCatching { withContext(Dispatchers.IO) { it.savedCameras() } }.getOrNull() }?.firstOrNull()
        }
    }

    /** Switch between the simulated camera and the real one. Drops any connection. */
    fun useSimulator(on: Boolean) {
        if (_simulated.value == on) return
        timer.stop()
        stopRemote()
        disconnect()
        pairJob?.cancel()
        _pairing.value = PairingState.Ready
        _simulated.value = on
        prefs.edit { putBoolean(KEY_SIMULATED, on) }
        refreshSaved()
    }

    // Pairing

    fun pair() {
        val c = core ?: return
        if (pairJob?.isActive == true) return
        _pairing.value = PairingState.Searching("Looking for the camera…")
        val pending = savedJob
        pairJob = scope.launch {
            pending?.join() // a forget still writing the store
            bluetoothFree()
            val progress = StepListener(onStep = { _pairing.value = PairingState.Searching(it) })
            _pairing.value = try {
                val cam = c.pair(SCAN_SECONDS, progress)
                _saved.value = cam
                PairingState.Paired(cam)
            } catch (e: CameraException) {
                PairingState.Failed(e.sentence)
            } finally {
                progress.close()
            }
        }
    }

    /** Back to the instructions (stops a pairing in progress). */
    fun resetPairing() {
        pairJob?.cancel()
        pairJob = null
        _pairing.value = PairingState.Ready
    }

    /** Forget the paired camera (every saved pairing of the current mode) on this phone. */
    fun forget() {
        val c = core ?: return
        timer.stop()
        stopRemote()
        disconnect()
        savedJob?.cancel()
        _saved.value = null
        _pairing.value = PairingState.Ready
        if (!_simulated.value) wifiAccess.forgetAll()
        savedJob = scope.launch {
            withContext(Dispatchers.IO) {
                runCatching { c.savedCameras().forEach { c.forget(it.address) } }
            }
        }
    }

    /** Set the camera's clock from the phone, over Bluetooth. */
    fun syncClock() {
        val c = core ?: return
        val cam = _saved.value ?: return
        if (_syncingClock.value || _state.value is ConnectionState.Connecting) return
        _syncingClock.value = true
        scope.launch {
            val text = try {
                bluetoothFree()
                c.sync(cam.address, null, null)
                clockWasSet()
                "Camera clock set from this phone"
            } catch (e: CameraException) {
                e.sentence
            } finally {
                _syncingClock.value = false
            }
            _messages.tryEmit(text)
        }
    }

    // The gallery connection

    /** Connect to the paired camera's gallery over Wi-Fi. */
    fun connect() {
        val c = core ?: return
        val cam = _saved.value ?: return
        if (_state.value is ConnectionState.Connecting || _state.value is ConnectionState.Connected) return
        _state.value = ConnectionState.Connecting("Connecting to the camera…")
        connectJob = scope.launch {
            val progress = StepListener(
                onStep = { step -> _state.update { if (it is ConnectionState.Connecting) it.copy(step = step) else it } },
                onState = { s ->
                    _state.update {
                        if (it is ConnectionState.Connecting) it.copy(awaitingOk = s == CoreState.AWAITING_CAMERA_OK) else it
                    }
                },
            )
            try {
                bluetoothFree()
                attach(c.connectGallery(cam.address, progress))
                if (_clockOnConnect.value) clockWasSet()
            } catch (e: CameraException) {
                _state.value = ConnectionState.Failed(e.sentence)
            } finally {
                progress.close()
            }
        }
    }

    fun disconnect() {
        importCancel?.cancel()
        connectJob?.cancel()
        connectJob = null
        scope.launch {
            replace(null)
            _state.value = ConnectionState.Idle
        }
    }

    private suspend fun attach(cam: Camera, usb: Boolean = false) {
        replace(cam)
        _state.value = ConnectionState.Connected(cam.info(), cam.photoCount().toInt(), usb)
        catalogJob = scope.launch { loadCatalog(cam) }
        scope.launch { refreshHero(cam) }
    }

    private suspend fun replace(next: Camera?) {
        // Not destroyed by hand: calls still in flight on other coroutines may use it.
        // Ended, it answers Disconnected; it is freed once nothing refers to it.
        camera?.let { old -> runCatching { old.endSession() } }
        camera = next
        catalogJob?.cancel()
        catalogJob = null
        _catalog.value = emptyMap()
        if (next == null) {
            usbLink?.close()
            usbLink = null
        }
        thumbs.evictAll()
        infos.evictAll()
        turns.evictAll()
        originals.evictAll()
        lengths.evictAll()
    }

    // USB (USB CARD READER)

    /** The camera on the phone's USB port, if any, and its USB MODE. */
    val usb by lazy { AndroidUsb(context) }
    private var usbLink: UsbLink? = null

    /** Connect over the USB cable (the camera in USB CARD READER mode; the simulator pretends). */
    fun connectUsb() {
        val simulated = _simulated.value
        val device = (usb.camera.value as? UsbCamera.CardReader)?.device
        if (!simulated && device == null) {
            say(
                if (usb.camera.value is UsbCamera.Webcam) {
                    "The camera is in USB WEBCAM mode. Set USB MODE to USB CARD READER on the camera."
                } else {
                    "Connect the camera with a USB-C cable and set its USB MODE to USB CARD READER."
                },
            )
            return
        }
        val current = _state.value
        if (current is ConnectionState.Connecting || current is ConnectionState.Connected && current.usb) return
        stopRemote()
        importCancel?.cancel()
        connectJob?.cancel()
        _state.value = ConnectionState.Connecting("Opening the camera on USB…")
        connectJob = scope.launch {
            try {
                replace(null)
                val cam = if (simulated) {
                    openSimulatedUsbCamera(SIM_USB_PHOTOS)
                } else {
                    val link = usb.open(device!!)
                    usbLink = link
                    try {
                        openUsbCamera(link.fd, link.label)
                    } catch (e: CameraException) {
                        link.close()
                        usbLink = null
                        throw e
                    }
                }
                attach(cam, usb = true)
            } catch (e: CameraException) {
                _state.value = ConnectionState.Failed(e.sentence)
            }
        }
    }

    // What's on the card

    private val index = ImportIndex(File(context.filesDir, "imported.txt"))

    /** Every file this app has imported. */
    val imported: StateFlow<ImportHistory> get() = index.history

    private val _mediaAccess = MutableStateFlow(MediaAccess.of(context))

    /** Whether the app sees photos and videos saved before a reinstall ([MediaAccess]). */
    val mediaAccess: StateFlow<MediaAccess> = _mediaAccess.asStateFlow()

    /**
     * Just allowed to see more of the phone's photos: what's already in the X-T200
     * folders counts as imported, so "Import new" and "New" leave it out (as after
     * a reinstall, when the history starts empty).
     */
    private fun recogniseEarlierCopies() {
        scope.launch(Dispatchers.IO) {
            val added = index.addAll(savedCameraFiles(context))
            Diagnostics.info("history", "recognised $added files already on the phone")
        }
    }

    /** Forget which files were imported (the next "Import new" copies everything missing). */
    fun forgetImported() = index.clear()

    /** Files on the card not imported yet, once the card is described; null while unknown. */
    val newCount: StateFlow<Int?> by lazy {
        combine(_state, _catalog, index.history) { state, catalog, imported ->
            val count = (state as? ConnectionState.Connected)?.photoCount ?: return@combine null
            if (catalog.size < count) return@combine null
            catalog.values.count { !imported.contains(it.name, it.size.toLong(), it.captured) }
        }.stateIn(scope, SharingStarted.Eagerly, null)
    }

    private val _catalog = MutableStateFlow<Map<Int, PhotoInfo>>(emptyMap())

    /** Details of the files on the card (handle → info), filled in the background after connecting. */
    val catalog: StateFlow<Map<Int, PhotoInfo>> = _catalog.asStateFlow()
    private var catalogJob: Job? = null

    private suspend fun loadCatalog(cam: Camera) {
        val count = cam.photoCount().toInt()
        val found = HashMap<Int, PhotoInfo>(count)
        // Published in batches (the first screenful soon, then a few times a second):
        // each update regroups the gallery, so not once per file on a full card.
        var published = 0L
        for (h in 1..count) {
            if (camera !== cam) return // disconnected or replaced
            val info = infos.get(h) ?: guarded(cam) { cam.photo(h.toUInt()) } ?: continue
            infos.put(h, info)
            found[h] = info
            val now = SystemClock.uptimeMillis()
            if (h == count || h == FIRST_SCREEN || h > FIRST_SCREEN && now - published >= CATALOG_EVERY_MS) {
                _catalog.value = HashMap(found)
                published = now
            }
        }
    }

    // The latest photo: Home's backdrop and the app's colours

    private val heroFile get() = File(context.filesDir, "hero.jpg")
    private val _hero = MutableStateFlow<ImageBitmap?>(null)

    /** The newest photo seen on the camera (kept between runs). */
    val hero: StateFlow<ImageBitmap?> = _hero.asStateFlow()
    private val _heroCaption = MutableStateFlow(prefs.getString(KEY_HERO_CAPTION, null))

    /** When the [hero] photo was taken, e.g. "Sat 21 Nov · 18:42". */
    val heroCaption: StateFlow<String?> = _heroCaption.asStateFlow()

    init {
        loadHero()
        // Unplugged (or switched to webcam mode) while connected over USB.
        scope.launch {
            usb.camera.collect { cam ->
                val s = _state.value
                if (cam !is UsbCamera.CardReader && s is ConnectionState.Connected && s.usb && !_simulated.value) {
                    importCancel?.cancel()
                    replace(null)
                    _state.value = ConnectionState.Idle
                    say("The camera was unplugged.")
                }
            }
        }
    }

    private fun loadHero() {
        scope.launch {
            _hero.value = withContext(Dispatchers.IO) {
                heroFile.takeIf { it.exists() }?.let { BitmapFactory.decodeFile(it.path) }?.asImageBitmap()
            }
        }
    }

    private suspend fun refreshHero(cam: Camera) {
        if (cam.photoCount() == 0u) return
        val info = guarded(cam) { cam.photo(1u) } ?: return
        val bytes = guarded(cam) { cam.preview(1u) } ?: return
        val turn = orientation(cam, 1)
        val bitmap = withContext(Dispatchers.Default) { decodeBitmap(bytes, HERO_MAX, orientation = turn) } ?: return
        val seed = withContext(Dispatchers.Default) { themeColor(bitmap) }
        withContext(Dispatchers.IO) {
            runCatching { heroFile.outputStream().use { bitmap.compress(Bitmap.CompressFormat.JPEG, 88, it) } }
        }
        _hero.value = bitmap.asImageBitmap()
        val caption = info.captured?.let(::captionOf)
        _heroCaption.value = caption
        prefs.edit { putString(KEY_HERO_CAPTION, caption) }
        if (seed != null) settings.update { it.copy(photoSeed = seed) }
    }

    /** The photo's most suitable theme colour (Material Color Utilities' quantizer + score). */
    private fun themeColor(bitmap: Bitmap): Int? {
        val small = Bitmap.createScaledBitmap(bitmap, 112, (112f * bitmap.height / bitmap.width).toInt().coerceAtLeast(1), true)
        val pixels = IntArray(small.width * small.height)
        small.getPixels(pixels, 0, small.width, 0, 0, small.width, small.height)
        val colors = QuantizerCelebi.quantize(pixels, 128)
        return Score.score(colors, 1, null, true).firstOrNull()
    }

    private fun captionOf(iso: String): String? = runCatching {
        LocalDateTime.parse(iso).format(DateTimeFormatter.ofPattern("EEE d MMM · HH:mm"))
    }.getOrNull()

    /** Where imports are going, e.g. `Pictures/X-T200, by day · phone-sized`. */
    fun destination(): String = settings.saving.value.let {
        it.photos.describe(FolderLayout.Flat) + when (it.layout) {
            FolderLayout.ByDay -> ", by day"
            FolderLayout.ByMonth -> ", by month"
            FolderLayout.Flat -> ""
        } + if (it.photoSize == PhotoSize.PhoneSized && !connectedOverUsb()) " · phone-sized" else ""
    }

    private fun connectedOverUsb() = (_state.value as? ConnectionState.Connected)?.usb == true

    private fun sinkFor(s: Saving): ImportSinkFfi {
        fun one(t: SaveTarget): ImportSinkFfi = when (t) {
            is SaveTarget.Media -> MediaStoreSink(context, t.root, s.layout)
            is SaveTarget.Folder -> FolderSink(context, Uri.parse(t.uri), s.layout)
        }
        val photos = one(s.photos)
        return s.videos?.let { RoutingSink(photos, one(it)) } ?: photos
    }

    // Import

    private val _import = MutableStateFlow<ImportState>(ImportState.Idle)
    val import: StateFlow<ImportState> = _import.asStateFlow()
    private var importCancel: ImportCancel? = null

    /**
     * Copy every photo the phone doesn't have yet into its gallery. Runs in the
     * repository, not the screen, so leaving the screen doesn't stop it.
     */
    fun startImport(handles: List<Int>? = null) {
        val cam = camera ?: return
        if (_import.value is ImportState.Running) return
        val count = handles?.size ?: (_state.value as? ConnectionState.Connected)?.photoCount ?: 0
        val cancel = ImportCancel().also { importCancel = it }
        _import.value = ImportState.Running(done = 0, count = count)
        scope.launch {
            val saving = settings.saving.value
            // "Import new" skips what was imported before; a chosen selection is copied regardless.
            val sink = IndexedSink(sinkFor(saving), index, skipImported = handles == null)
            withContext(Dispatchers.IO) {
                for (root in MediaRoot.entries) MediaStoreSink(context, root).sweep()
            }
            val tracker = ImportTracker(_import)
            // Wi-Fi power saving holds downloads to about a third of the link's speed.
            val fast = context.getSystemService(android.net.wifi.WifiManager::class.java)
                ?.createWifiLock(android.net.wifi.WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "xt200:import")
                ?.apply { setReferenceCounted(false); runCatching { acquire() } }
            _import.value = try {
                val byDate = saving.layout != FolderLayout.Flat
                // The core keeps originals over USB and for RAW and video files.
                val phoneSized = saving.photoSize == PhotoSize.PhoneSized
                ImportState.Done(cam.import(handles?.map { it.toUInt() }, byDate, phoneSized, sink, tracker, cancel))
            } catch (e: CameraException) {
                val copied = (_import.value as? ImportState.Running)?.copied ?: 0
                if (e is CameraException.Disconnected) {
                    replace(null)
                    _state.value = ConnectionState.Failed(e.sentence)
                }
                ImportState.Failed(e.sentence, copied)
            } finally {
                runCatching { fast?.release() }
                tracker.close()
                importCancel = null
            }
        }
    }

    /** Stop after the current chunk; what is copied so far stays. */
    fun stopImport() {
        importCancel?.cancel()
        _import.update { if (it is ImportState.Running) it.copy(stopping = true) else it }
    }

    /** Forget the last import's result (after the user has seen it). */
    fun clearImport() {
        if (_import.value !is ImportState.Running) _import.value = ImportState.Idle
    }

    // The ongoing link (for the foreground service)

    private val remoteActive = MutableStateFlow(false)

    /** Non-null while the app is connected or connecting: the process must stay alive. */
    val link: StateFlow<LinkStatus?> by lazy {
        val sharing = combine(_share, _locationSentAt, ::Pair)
        // Without the seconds: the notification only changes with each photo.
        val timerRun = timer.run.map { r -> r?.takeIf { it.running }?.copy(secondsLeft = 0) }.distinctUntilChanged()
        val shutter = combine(tileShutter, timerRun, ::Pair)
        combine(_state, _import, remoteActive, _saved, combine(sharing, shutter, ::Pair)) { state, import, remote, saved, (sharingNow, shutterNow) ->
            val (share, sentAt) = sharingNow
            val (tile, timed) = shutterNow
            val name = saved?.model?.let(::modelName) ?: "camera"
            val location = share.active
            when {
                import is ImportState.Running -> LinkStatus(
                    title = "Importing from $name",
                    text = if (import.stopping) "Stopping…" else "${import.done.coerceAtMost(import.count)} of ${import.count}",
                    progress = import.progress,
                    importing = true,
                    withLocation = location,
                )
                timed != null -> LinkStatus(
                    title = if (timed.plan.interval) "Interval shooting with $name" else "Self-timer on $name",
                    text = timed.progressText(),
                    withLocation = location,
                    timer = true,
                )
                remote -> LinkStatus("Remote shooting", "Live view from $name", withLocation = location)
                state is ConnectionState.Connected ->
                    LinkStatus("Connected to $name", "${state.photoCount} photos on the card", withLocation = location)
                state is ConnectionState.Connecting -> LinkStatus("Connecting to $name", state.step, withLocation = location)
                location -> LinkStatus(
                    title = "Sharing location with $name",
                    text = when (share) {
                        is LocationShare.Sharing -> when {
                            sentAt != null -> "Location sent at " + DateFormat.getTimeFormat(context).format(sentAt)
                            !share.haveFix -> "Waiting for the phone's location"
                            else -> "Connected; the camera hasn't asked yet"
                        }
                        is LocationShare.Retrying -> "Camera off or out of reach; trying again"
                        else -> "Connecting over Bluetooth…"
                    },
                    sharingOnly = true,
                    withLocation = true,
                )
                tile && saved != null -> LinkStatus(
                    title = "Shutter ready",
                    text = "Bluetooth stays connected to $name for a few minutes",
                    shutterOnly = true,
                )
                else -> null
            }
        }.stateIn(scope, SharingStarted.Eagerly, null)
    }

    // Remote shooting

    /**
     * Start (or rejoin) remote shooting. The camera runs one Wi-Fi function at a
     * time, so a gallery connection is closed first. The session outlives the
     * screen (rotation) until [leaveRemote].
     */
    fun startRemote(): LiveSession {
        live?.let { if (it.status.value !is LiveStatus.Ended) return it }
        val c = core
        val address = _saved.value?.address
        return LiveSession(scope) { progress ->
            importCancel?.cancel()
            connectJob?.cancel()
            replace(null)
            _state.value = ConnectionState.Idle
            if (c == null || address == null) throw CameraException.NotPaired("Pair with the camera first.")
            bluetoothFree()
            c.connectRemote(address, progress).also { if (_clockOnConnect.value) clockWasSet() }
        }.also {
            live = it
            remoteActive.value = true
            it.start()
        }
    }

    /** Leave remote shooting, staying connected for the gallery (no second OK on the camera). */
    fun leaveRemote() {
        val session = live ?: return
        timer.stop(TimerTarget.Remote)
        live = null
        remoteActive.value = false
        scope.launch {
            val cam = session.handOffToGallery() ?: return@launch
            attach(cam)
        }
    }

    /** Leave remote shooting and close the connection. */
    fun stopRemote() {
        timer.stop(TimerTarget.Remote)
        live?.stop()
        live = null
        remoteActive.value = false
    }

    // Self-timer and interval shooting

    private val _timerPlan = MutableStateFlow(TimerPlan())

    /** What a tap on either shutter does. Not kept between runs of the app. */
    val timerPlan: StateFlow<TimerPlan> = _timerPlan.asStateFlow()

    fun setTimerPlan(plan: TimerPlan) {
        _timerPlan.value = plan
        timer.clear()
    }

    /** Keeps the phone awake enough to press on time with the screen off. */
    private val timerWake by lazy {
        context.getSystemService(android.os.PowerManager::class.java)
            .newWakeLock(android.os.PowerManager.PARTIAL_WAKE_LOCK, "xt200:timer")
            .apply { setReferenceCounted(false) }
    }

    /** Runs in the repository, not a screen: rotating or leaving the shutter doesn't stop it. */
    val timer = ShotTimer(scope) { target ->
        when (target) {
            TimerTarget.Bluetooth -> if (pressOnce()) Shot.Taken else Shot.Missed
            TimerTarget.Remote -> live?.shootAndWait() ?: Shot.Over
        }.also { Diagnostics.info("timer", "$target: $it") }
    }

    fun startTimer(target: TimerTarget) = timer.start(_timerPlan.value, target)

    init {
        scope.launch {
            timer.run.map { r -> r?.takeIf { it.running }?.let { it.plan to it.taken + it.missed } }
                .distinctUntilChanged()
                .collect { running ->
                    // Renewed with every shot, so it can never outlive a stuck timer for long.
                    if (running != null) {
                        val (plan, _) = running
                        timerWake.acquire(maxOf(plan.delaySec, plan.everySec) * 1000L + TIMER_WAKE_SPARE_MS)
                    } else if (timerWake.isHeld) {
                        timerWake.release()
                    }
                }
        }
    }

    /** Press and release over Bluetooth; false if the link isn't up. */
    private suspend fun pressOnce(): Boolean {
        if (!shutter(ShutterAction.PRESS)) return false
        try {
            delay(TILE_PRESS_MS)
        } finally {
            // Never leave the shutter held.
            shutter(ShutterAction.RELEASE)
        }
        return true
    }

    // Location sharing

    private val phoneLocation = PhoneLocation(context)
    private val feed = LocationFeed()

    private val _shareOn = MutableStateFlow(prefs.getBoolean(KEY_SHARE_LOCATION, false))

    /** The user wants the phone's location shared with the camera. */
    val shareLocationOn: StateFlow<Boolean> = _shareOn.asStateFlow()

    private val _share = MutableStateFlow<LocationShare>(LocationShare.Off)
    val locationShare: StateFlow<LocationShare> = _share.asStateFlow()

    private val _locationSentAt = MutableStateFlow<Long?>(null)

    /** When a location last went to the camera (epoch ms), this run of the app. */
    val locationSentAt: StateFlow<Long?> = _locationSentAt.asStateFlow()

    private val haveFix = MutableStateFlow(false)
    private val locationGranted = MutableStateFlow(context.hasLocationPermission())
    private val locationEnabled = MutableStateFlow(phoneLocation.enabled)

    /** The sharing link holds the camera's Bluetooth. */
    private val sharingLink = MutableStateFlow(false)

    /** The Bluetooth shutter screen is open: keep the link up even without sharing. */
    private val shutterOpen = MutableStateFlow(false)

    private val _linkUp = MutableStateFlow(false)

    /** The Bluetooth link is connected: the shutter works. */
    val bluetoothLinkUp: StateFlow<Boolean> = _linkUp.asStateFlow()

    private val _linkProblem = MutableStateFlow<String?>(null)

    /** Why the Bluetooth link is down (it keeps retrying), if it failed. */
    val bluetoothLinkProblem: StateFlow<String?> = _linkProblem.asStateFlow()

    /** The Bluetooth shutter screen opened or closed. */
    fun setShutterOpen(open: Boolean) {
        shutterOpen.value = open
    }

    /** The Quick Settings tile holds the link, for [TILE_HOLD_MS] after its last tap. */
    private val tileShutter = MutableStateFlow(false)

    /** The Quick Settings shutter holds the Bluetooth link. */
    val tileShutterHeld: StateFlow<Boolean> = tileShutter.asStateFlow()
    private var tileRelease: Job? = null

    /**
     * One shot from the Quick Settings tile: bring the Bluetooth link up if needed
     * (the camera must be on, or wake on a half-press), press and release. The link
     * then stays up a while so the next tap is instant.
     */
    suspend fun tileShot(): TileShot = withContext(Dispatchers.Main.immediate) {
        if (_saved.value == null) return@withContext TileShot.NotPaired
        val busy = _state.value.let { it is ConnectionState.Connecting || it is ConnectionState.Connected && !it.usb } || remoteActive.value
        if (busy) return@withContext TileShot.Busy
        tileRelease?.cancel()
        tileShutter.value = true
        try {
            val up = withTimeoutOrNull(TILE_CONNECT_MS) { _linkUp.first { it } } != null
            if (!up) return@withContext TileShot.NoAnswer
            if (pressOnce()) TileShot.Taken else TileShot.NoAnswer
        } finally {
            // Let go of the link after a while.
            tileRelease = scope.launch {
                delay(TILE_HOLD_MS)
                tileShutter.value = false
            }
        }
    }

    /** Let go of the link the tile holds (the notification's Stop). */
    fun releaseTileShutter() {
        tileRelease?.cancel()
        tileShutter.value = false
    }

    /** Remote Release over Bluetooth. False if the link isn't up (nothing is sent). */
    fun shutter(action: ShutterAction): Boolean = feed.shutter(action).also {
        if (!it) Diagnostics.info("shutter", "$action not sent: Bluetooth not connected")
    }

    fun setShareLocation(on: Boolean) {
        _shareOn.value = on
        prefs.edit { putBoolean(KEY_SHARE_LOCATION, on) }
        refreshPermissions()
    }

    /** Re-read the location permission and setting (after a permission dialog, or on resume). */
    fun refreshPermissions() {
        locationGranted.value = context.hasLocationPermission()
        locationEnabled.value = phoneLocation.enabled
        val access = MediaAccess.of(context)
        if (access > _mediaAccess.getAndUpdate { access }) recogniseEarlierCopies()
    }

    /** What sharing should do now. */
    private sealed interface SharePlan {
        data class Show(val state: LocationShare) : SharePlan
        /** [location]: sharing is wanted (else the link is up for the shutter only). */
        data class Run(val core: CompanionCore, val address: String, val location: Boolean) : SharePlan
    }

    init {
        ContextCompat.registerReceiver(
            context,
            object : BroadcastReceiver() {
                override fun onReceive(c: Context, i: Intent) {
                    locationEnabled.value = phoneLocation.enabled
                }
            },
            IntentFilter(LocationManager.MODE_CHANGED_ACTION),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        val allowed = combine(_shareOn, locationGranted, locationEnabled) { on, granted, enabled ->
            when {
                !on -> LocationShare.Off
                !granted -> LocationShare.NeedsPermission
                !enabled -> LocationShare.PhoneLocationOff
                else -> null
            }
        }
        // The phone's location, while sharing is on (also while paused, so a fix is ready).
        scope.launch {
            allowed.distinctUntilChanged().collectLatest { blocked ->
                haveFix.value = false
                feed.clear()
                if (blocked != null) return@collectLatest
                phoneLocation.updates().collect {
                    feed.set(it.toGeo())
                    haveFix.value = true
                    _share.update { s -> if (s is LocationShare.Sharing) s.copy(haveFix = true) else s }
                }
            }
        }
        val busy = combine(_state, remoteActive, _syncingClock, _pairing) { state, remote, clock, pairing ->
            state is ConnectionState.Connecting || state is ConnectionState.Connected && !state.usb || remote || clock ||
                pairing is PairingState.Searching
        }
        // Wi-Fi, pairing and the clock sync take the camera's Bluetooth: its timer can't go on.
        scope.launch { busy.collect { if (it) timer.stop(TimerTarget.Bluetooth) } }
        scope.launch {
            val shutterWanted = combine(shutterOpen, tileShutter, timer.run) { open, tile, run ->
                open || tile || run?.let { it.running && it.target == TimerTarget.Bluetooth } == true
            }
            combine(allowed, busy, _saved, _simulated, shutterWanted) { blocked, busy, saved, _, shutter ->
                val c = core
                when {
                    blocked != null && !shutter -> SharePlan.Show(blocked)
                    saved == null || c == null -> SharePlan.Show(blocked ?: LocationShare.Off)
                    busy -> SharePlan.Show(if (blocked != null) blocked else LocationShare.Paused)
                    else -> SharePlan.Run(c, saved.address, location = blocked == null)
                }
            }.distinctUntilChanged().collectLatest { plan ->
                when (plan) {
                    is SharePlan.Show -> _share.value = plan.state
                    is SharePlan.Run -> {
                        // Shutter only: the location card keeps saying why sharing is off.
                        if (!plan.location) allowed.first()?.let { _share.value = it }
                        shareLocation(plan.core, plan.address, plan.location)
                    }
                }
            }
        }
    }

    /** Keep the sharing link up, reconnecting with a growing pause, until cancelled. */
    private suspend fun shareLocation(c: CompanionCore, address: String, location: Boolean) {
        var pause = SHARE_RETRY_MIN_MS
        while (true) {
            if (location) _share.value = LocationShare.Connecting
            val events = ShareEvents(location)
            try {
                sharingLink.value = true
                c.shareLocation(address, feed, events, null)
            } catch (e: CameraException) {
                if (events.connected) pause = SHARE_RETRY_MIN_MS
                if (location) _share.value = LocationShare.Retrying(e.sentence)
                _linkProblem.value = e.sentence
            } finally {
                events.open = false
                sharingLink.value = false
                _linkUp.value = false
            }
            // A camera that stops answering is usually asleep: try again as soon as it
            // advertises (woken), but not sooner than the shortest pause.
            delay(SHARE_RETRY_MIN_MS)
            val rest = pause - SHARE_RETRY_MIN_MS
            if (rest > 0) {
                // The rest of the pause, cut short only by the camera being seen.
                val woke = withTimeoutOrNull(rest) {
                    if (!c.isSimulated() && bleCentral.awaitAdvertising(address)) true else awaitCancellation()
                } == true
                if (woke) Diagnostics.info("ble", "camera advertising again; reconnecting now")
            }
            pause = (pause * 2).coerceAtMost(SHARE_RETRY_MAX_MS)
        }
    }

    /** The camera takes one Bluetooth client: wait until the sharing link has let go. */
    private suspend fun bluetoothFree() {
        yield() // let the sharing loop see that the camera is now busy
        if (!sharingLink.value) return
        sharingLink.first { !it }
        delay(BLUETOOTH_HANDOVER_MS) // its disconnect finishes in the background
    }

    /** Called from the core's threads; only writes state flows and prefs. */
    private inner class ShareEvents(private val location: Boolean) : ShareListener {
        @Volatile var open = true
        @Volatile var connected = false

        override fun onEvent(event: ShareEvent) {
            if (!open) return
            when (event) {
                ShareEvent.Connected -> {
                    connected = true
                    _linkUp.value = true
                    _linkProblem.value = null
                    if (location) _share.value = LocationShare.Sharing(asked = false, haveFix = haveFix.value)
                }
                is ShareEvent.Shutter -> Diagnostics.info("shutter", "${event.action} reached the camera")
                ShareEvent.Asked -> _share.update { if (it is LocationShare.Sharing) it.copy(asked = true) else it }
                ShareEvent.TimeSet -> clockWasSet()
                is ShareEvent.Sent -> {
                    _locationSentAt.value = System.currentTimeMillis()
                    if (event.asked) _share.update { if (it is LocationShare.Sharing) it.copy(asked = true) else it }
                }
            }
        }
    }

    // Photos

    fun cachedThumbnail(handle: Int): ImageBitmap? = thumbs.get(handle)

    /** The camera's thumbnail, decoded off the main thread and cached. */
    suspend fun thumbnail(handle: Int): ImageBitmap? {
        thumbs.get(handle)?.let { return it }
        val cam = camera ?: return null
        val bytes = guarded(cam) { cam.thumbnail(handle.toUInt()) } ?: return null
        val turn = orientation(cam, handle)
        // The camera's 160×120 thumbnails carry black bands around 3:2 and 16:9 frames.
        val image = withContext(Dispatchers.Default) {
            decodeBitmap(bytes, PREVIEW_MAX, orientation = turn)?.let(::trimBands)?.asImageBitmap()
        } ?: return null
        thumbs.put(handle, image)
        return image
    }

    suspend fun photo(handle: Int): PhotoInfo? {
        infos.get(handle)?.let { return it }
        val cam = camera ?: return null
        return guarded(cam) { cam.photo(handle.toUInt()) }?.also { infos.put(handle, it) }
    }

    /** Whether the photo was held upright (EXIF orientation 5–8), once known. */
    fun isPortrait(handle: Int): Boolean = (turns.get(handle) ?: 1) >= 5

    /**
     * A phone-sized JPEG of the photo, decoded. Its EXIF goes to [details]. A video
     * shows its thumbnail: the camera has no small copy of one, only the whole file.
     */
    suspend fun preview(handle: Int): ImageBitmap? {
        val cam = camera ?: return null
        if (photo(handle)?.kind == PhotoKind.MOVIE) return thumbnail(handle)
        val bytes = guarded(cam) { cam.preview(handle.toUInt()) } ?: return null
        val fromPreview = withContext(Dispatchers.Default) { PhotoDetails.read(bytes) }
        fromPreview?.let { details.put(handle, it) }
        if (fromPreview?.complete != true) {
            // The camera's resized copy may lack the maker notes (film simulation) or
            // all its EXIF: read them from the original's start, after the picture.
            scope.launch {
                val head = guarded(cam) { cam.exif(handle.toUInt()) } ?: return@launch
                if (head.isEmpty() || camera !== cam) return@launch
                withContext(Dispatchers.Default) { PhotoDetails.read(head) }?.let { details.put(handle, it) }
            }
        }
        return decode(bytes, hardware = true, orientation = orientation(cam, handle))
    }

    /**
     * The photo's EXIF orientation (1 upright, 6 and 8 portrait), asked of the camera
     * once per JPEG: its thumbnails and resized copies come unturned. 1 if unknown.
     */
    private suspend fun orientation(cam: Camera, handle: Int): Int {
        turns.get(handle)?.let { return it }
        val info = infos.get(handle) ?: guarded(cam) { cam.photo(handle.toUInt()) }?.also { infos.put(handle, it) }
        if (info?.kind != PhotoKind.JPEG) return 1
        val turn = guarded(cam) { cam.orientation(handle.toUInt()) }?.toInt() ?: return 1
        turns.put(handle, turn)
        return turn
    }

    /**
     * The photo's original JPEG, whole, for showing it at full resolution. Null for
     * videos, RAW and other files. Cancelling stops the download after the current piece.
     */
    suspend fun original(handle: Int): ByteArray? {
        originals.get(handle)?.let { return it }
        val cam = camera ?: return null
        if (photo(handle)?.kind != PhotoKind.JPEG) return null
        val bytes = guarded(cam) { cam.download(handle.toUInt()) } ?: return null
        if (camera === cam) originals.put(handle, bytes)
        return bytes
    }

    /** A movie's length in milliseconds, read from its header on the card; null for other files or if unknown. */
    suspend fun movieLength(handle: Int): Long? {
        lengths.get(handle)?.let { return it.takeIf { ms -> ms >= 0 } }
        val cam = camera ?: return null
        if (photo(handle)?.kind != PhotoKind.MOVIE) return null
        // Null from [guarded] is a refusal (try again later); no length is remembered.
        val ms = guarded(cam) { cam.movieDurationMs(handle.toUInt())?.toLong() ?: -1L } ?: return null
        if (camera === cam) lengths.put(handle, ms)
        return ms.takeIf { it >= 0 }
    }

    /**
     * The phone's copy of a file on the card, saved by an earlier import to where
     * imports go now (same name and size, or its phone-sized copy), or null. Used
     * to play movies, and to share or delete the copy.
     */
    suspend fun savedCopy(handle: Int): Uri? {
        val info = photo(handle) ?: return null
        val s = settings.saving.value
        val target = if (info.kind == PhotoKind.MOVIE) s.videos ?: s.photos else s.photos
        return withContext(Dispatchers.IO) {
            val day = info.captured?.take(10)
            SavedCopies.find(context, target, s.layout, info.name, info.size.toLong(), day)
                // A phone-sized copy (DSCF0001_S.JPG) is smaller than the camera's file.
                ?: if (info.kind == PhotoKind.JPEG) SavedCopies.find(context, target, s.layout, phoneSizedName(info.name), null, day) else null
        }
    }

    private val _copiesChanged = MutableStateFlow(0)

    /** Goes up when a saved copy is deleted from the phone, so screens look again. */
    val copiesChanged: StateFlow<Int> = _copiesChanged.asStateFlow()

    /** A saved copy was deleted (Share and delete in the viewer). */
    fun copyDeleted() = _copiesChanged.update { it + 1 }

    /** The photo's EXIF orientation (1–8), as [preview] turned it. 1 if unknown. */
    suspend fun orientation(handle: Int): Int {
        val cam = camera ?: return turns.get(handle) ?: 1
        return orientation(cam, handle)
    }

    private val details = LruCache<Int, PhotoDetails>(200)

    /** Exposure details from the photo's EXIF, once its [preview] has loaded (or the original's start). */
    fun details(handle: Int): PhotoDetails? = details.get(handle)

    /**
     * Camera refusals come back as null; a lost link on the current camera moves the
     * app to Failed. Errors from a camera that was already replaced are ignored.
     */
    private suspend fun <T> guarded(cam: Camera, call: suspend () -> T): T? = try {
        call()
    } catch (e: CameraException.Disconnected) {
        if (camera === cam) {
            replace(null)
            _state.value = ConnectionState.Failed(e.sentence)
        }
        null
    } catch (e: CameraException) {
        null
    } catch (e: kotlinx.coroutines.CancellationException) {
        // Also an IllegalStateException: a caller that stopped waiting (a thumbnail
        // scrolled away). Not a released camera; let it cancel.
        throw e
    } catch (e: IllegalStateException) {
        // A camera object already released: treat as gone.
        Diagnostics.warn("camera", "call on a released camera: ${e.message}")
        null
    }

    /**
     * For display. Big ones ([hardware]: previews, up to 2560 px) go straight into
     * graphics memory: no 20 MB copy on the heap, no upload on first draw. The
     * many small thumbnails stay ordinary bitmaps.
     */
    private suspend fun decode(bytes: ByteArray, hardware: Boolean = false, orientation: Int = 1): ImageBitmap? =
        withContext(Dispatchers.Default) { decodeBitmap(bytes, PREVIEW_MAX, hardware, orientation)?.asImageBitmap() }

    /**
     * Decode a JPEG no larger than [max] px on its long side (USB previews are
     * full-size originals). [hardware] bitmaps can be drawn but not read.
     * Turned upright by the EXIF [orientation]. Null for anything that isn't a picture.
     */
    private fun decodeBitmap(bytes: ByteArray, max: Int, hardware: Boolean = false, orientation: Int = 1): Bitmap? {
        if (bytes.isEmpty()) return null
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= max) sample *= 2
        val opts = BitmapFactory.Options().apply {
            inSampleSize = sample
            // A hardware bitmap can't be turned: decode, turn, then move it over.
            if (hardware && orientation == 1) inPreferredConfig = Bitmap.Config.HARDWARE
        }
        val decoded = runCatching { BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts) }.getOrNull() ?: return null
        if (orientation == 1) return decoded
        val turned = upright(decoded, orientation)
        if (!hardware) return turned
        return (turned.copy(Bitmap.Config.HARDWARE, false) ?: return turned).also { turned.recycle() }
    }

    private companion object {
        const val KEY_SIMULATED = "simulated"
        const val KEY_CLOCK_ON_CONNECT = "clock_on_connect"
        const val KEY_CLOCK_SET_AT = "clock_set_at"
        const val KEY_SHARE_LOCATION = "share_location"
        const val KEY_HERO_CAPTION = "hero_caption"
        const val HERO_MAX = 1440
        const val PREVIEW_MAX = 2560
        const val FIRST_SCREEN = 24
        const val CATALOG_EVERY_MS = 400L
        val SIM_USB_PHOTOS = 40u
        const val SHARE_RETRY_MIN_MS = 5_000L

        /** The tile waits this long for the Bluetooth link, keeps it this long after a tap, and holds the button this long. */
        const val TILE_CONNECT_MS = 20_000L
        const val TILE_HOLD_MS = 3 * 60_000L
        const val TILE_PRESS_MS = 250L
        /** How long the wake lock outlasts the next timed shot. */
        private const val TIMER_WAKE_SPARE_MS = 120_000L
        const val SHARE_RETRY_MAX_MS = 60_000L
        const val BLUETOOTH_HANDOVER_MS = 800L
        val SCAN_SECONDS = 20u
    }
}

/** "FUJIFILM X-T200" → "X-T200". */
fun modelName(model: String): String =
    model.substringBefore('(').trim().removePrefix("FUJIFILM").trim().ifEmpty { model.trim() }

/**
 * [b] without the black bands a thumbnail was padded with: matching dark strips on
 * opposite edges (top and bottom, or left and right), each under a quarter of the
 * picture. A dark photo with only one dark edge is left alone.
 */
internal fun trimBands(b: Bitmap): Bitmap {
    val w = b.width
    val h = b.height
    if (w < 8 || h < 8 || b.config == Bitmap.Config.HARDWARE) return b
    val px = IntArray(w * h)
    b.getPixels(px, 0, w, 0, 0, w, h)
    fun dark(c: Int) = (c shr 16 and 0xff) < 28 && (c shr 8 and 0xff) < 28 && (c and 0xff) < 28
    // A few bright specks (JPEG noise) still count as dark.
    fun rowDark(y: Int) = (0 until w).count { !dark(px[y * w + it]) } <= w / 50
    fun colDark(x: Int) = (0 until h).count { !dark(px[it * w + x]) } <= h / 50
    fun run(limit: Int, isDark: (Int) -> Boolean): Int {
        var n = 0
        while (n < limit && isDark(n)) n++
        return n
    }
    val top = run(h / 4) { rowDark(it) }
    val bottom = run(h / 4) { rowDark(h - 1 - it) }
    val left = run(w / 4) { colDark(it) }
    val right = run(w / 4) { colDark(w - 1 - it) }
    // Bands come in pairs of about the same size; one more pixel skips the soft JPEG edge.
    fun pair(a: Int, z: Int, limit: Int) =
        if (a in 1 until limit && z in 1 until limit && kotlin.math.abs(a - z) <= maxOf(2, limit / 10)) a + 1 to z + 1 else 0 to 0
    val (t, bo) = pair(top, bottom, h / 4)
    val (l, r) = pair(left, right, w / 4)
    if (t == 0 && l == 0) return b
    return Bitmap.createBitmap(b, l, t, w - l - r, h - t - bo).also { if (it !== b) b.recycle() }
}

/** [b] turned and/or mirrored as EXIF [orientation] (2–8) says. */
internal fun upright(b: Bitmap, orientation: Int): Bitmap {
    val m = Matrix()
    when (orientation) {
        2 -> m.postScale(-1f, 1f)
        3 -> m.postRotate(180f)
        4 -> m.postScale(1f, -1f)
        5 -> { m.postRotate(90f); m.postScale(-1f, 1f) }
        6 -> m.postRotate(90f)
        7 -> { m.postRotate(-90f); m.postScale(-1f, 1f) }
        8 -> m.postRotate(-90f)
        else -> return b
    }
    return Bitmap.createBitmap(b, 0, 0, b.width, b.height, m, true).also { if (it !== b) b.recycle() }
}

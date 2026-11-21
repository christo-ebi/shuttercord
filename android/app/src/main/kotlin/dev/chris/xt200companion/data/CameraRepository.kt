package dev.chris.xt200companion.data

import android.content.Context
import android.graphics.BitmapFactory
import android.os.Build
import android.util.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.core.content.edit
import dev.chris.xt200companion.core.Camera
import dev.chris.xt200companion.core.CameraException
import dev.chris.xt200companion.core.CameraInfo
import dev.chris.xt200companion.core.CompanionCore
import dev.chris.xt200companion.core.ImportCancel
import dev.chris.xt200companion.core.PhotoInfo
import dev.chris.xt200companion.core.SavedCamera
import dev.chris.xt200companion.link.AndroidBleCentral
import dev.chris.xt200companion.link.AndroidWifiJoiner
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.BufferOverflow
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
    data class Connected(val info: CameraInfo, val photoCount: Int) : ConnectionState
    data class Failed(val message: String) : ConnectionState
}

/** What the ongoing notification says while the app holds a link to the camera. */
data class LinkStatus(
    val title: String,
    val text: String,
    /** 0..1 while importing. */
    val progress: Float? = null,
    val importing: Boolean = false,
)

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
    private val scope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate),
) {
    private val prefs = context.getSharedPreferences("app", Context.MODE_PRIVATE)

    private val simCore by lazy {
        CompanionCore.simulated(storeDir("simulator")).also { it.setClockOnConnect(_clockOnConnect.value) }
    }

    /** The real camera over the phone's Bluetooth and Wi-Fi; registers as the phone's model. */
    private val phoneCore: CompanionCore by lazy {
        CompanionCore(AndroidBleCentral(context), AndroidWifiJoiner(context), storeDir("phone"), Build.MODEL)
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
        stopRemote()
        disconnect()
        savedJob?.cancel()
        _saved.value = null
        _pairing.value = PairingState.Ready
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

    private suspend fun attach(cam: Camera) {
        replace(cam)
        _state.value = ConnectionState.Connected(cam.info(), cam.photoCount().toInt())
    }

    private suspend fun replace(next: Camera?) {
        camera?.let { old ->
            runCatching { old.endSession() }
            old.destroy()
        }
        camera = next
        thumbs.evictAll()
        infos.evictAll()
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
            val sink = MediaStoreSink(context)
            withContext(Dispatchers.IO) { sink.sweep() }
            val tracker = ImportTracker(_import)
            _import.value = try {
                ImportState.Done(cam.import(handles?.map { it.toUInt() }, true, sink, tracker, cancel))
            } catch (e: CameraException) {
                val copied = (_import.value as? ImportState.Running)?.copied ?: 0
                if (e is CameraException.Disconnected) {
                    replace(null)
                    _state.value = ConnectionState.Failed(e.sentence)
                }
                ImportState.Failed(e.sentence, copied)
            } finally {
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
        combine(_state, _import, remoteActive, _saved) { state, import, remote, saved ->
            val name = saved?.model?.let(::modelName) ?: "camera"
            when {
                import is ImportState.Running -> LinkStatus(
                    title = "Importing from $name",
                    text = if (import.stopping) "Stopping…" else "${import.done.coerceAtMost(import.count)} of ${import.count}",
                    progress = import.progress,
                    importing = true,
                )
                remote -> LinkStatus("Remote shooting", "Live view from $name")
                state is ConnectionState.Connected -> LinkStatus("Connected to $name", "${state.photoCount} photos on the card")
                state is ConnectionState.Connecting -> LinkStatus("Connecting to $name", state.step)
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
        live = null
        remoteActive.value = false
        scope.launch {
            val cam = session.handOffToGallery() ?: return@launch
            attach(cam)
        }
    }

    /** Leave remote shooting and close the connection. */
    fun stopRemote() {
        live?.stop()
        live = null
        remoteActive.value = false
    }

    // Photos

    fun cachedThumbnail(handle: Int): ImageBitmap? = thumbs.get(handle)

    /** The camera's thumbnail, decoded off the main thread and cached. */
    suspend fun thumbnail(handle: Int): ImageBitmap? {
        thumbs.get(handle)?.let { return it }
        val cam = camera ?: return null
        val bytes = guarded { cam.thumbnail(handle.toUInt()) } ?: return null
        val image = decode(bytes) ?: return null
        thumbs.put(handle, image)
        return image
    }

    suspend fun photo(handle: Int): PhotoInfo? {
        infos.get(handle)?.let { return it }
        val cam = camera ?: return null
        return guarded { cam.photo(handle.toUInt()) }?.also { infos.put(handle, it) }
    }

    /** A phone-sized JPEG of the photo, decoded. */
    suspend fun preview(handle: Int): ImageBitmap? {
        val cam = camera ?: return null
        val bytes = guarded { cam.preview(handle.toUInt()) } ?: return null
        return decode(bytes)
    }

    /** Camera refusals come back as null; a lost link moves the app to Failed. */
    private suspend fun <T> guarded(call: suspend () -> T): T? = try {
        call()
    } catch (e: CameraException.Disconnected) {
        replace(null)
        _state.value = ConnectionState.Failed(e.sentence)
        null
    } catch (e: CameraException) {
        null
    }

    private suspend fun decode(bytes: ByteArray): ImageBitmap? = withContext(Dispatchers.Default) {
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
    }

    private companion object {
        const val KEY_SIMULATED = "simulated"
        const val KEY_CLOCK_ON_CONNECT = "clock_on_connect"
        const val KEY_CLOCK_SET_AT = "clock_set_at"
        val SCAN_SECONDS = 20u
    }
}

/** "FUJIFILM X-T200" → "X-T200". */
fun modelName(model: String): String =
    model.substringBefore('(').trim().removePrefix("FUJIFILM").trim().ifEmpty { model.trim() }

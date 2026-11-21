package dev.chris.xt200companion.data

import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import dev.chris.xt200companion.core.Camera
import dev.chris.xt200companion.core.CameraException
import dev.chris.xt200companion.core.CameraInfo
import dev.chris.xt200companion.core.PhotoInfo
import dev.chris.xt200companion.core.openSimulatedCamera
import dev.chris.xt200companion.core.openSimulatedRemote

/** The UI-ready sentence every camera error carries. */
val CameraException.sentence: String
    get() = when (this) {
        is CameraException.Disconnected -> reason
        is CameraException.Refused -> reason
        is CameraException.Blocked -> reason
        is CameraException.Failed -> reason
        is CameraException.NotPaired -> reason
        is CameraException.Bluetooth -> reason
        is CameraException.Wifi -> reason
        is CameraException.Cancelled -> reason
    }

/** Where the app stands with the camera. The UI renders this and nothing else. */
sealed interface ConnectionState {
    data object Idle : ConnectionState
    data class Connecting(val step: String) : ConnectionState
    data class Connected(val info: CameraInfo, val photoCount: Int, val simulated: Boolean) : ConnectionState
    data class Failed(val message: String) : ConnectionState
}

/**
 * The single owner of the camera link. Lives as long as the process, not a screen,
 * so rotation, navigation or backgrounding never drop a connection mid-transfer.
 */
class CameraRepository(
    private val scope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate),
) {
    private val _state = MutableStateFlow<ConnectionState>(ConnectionState.Idle)
    val state: StateFlow<ConnectionState> = _state.asStateFlow()

    private var camera: Camera? = null
    private val thumbs = LruCache<Int, ImageBitmap>(600)
    private val infos = LruCache<Int, PhotoInfo>(4000)

    fun openSimulated(photos: Int = 48) {
        if (_state.value is ConnectionState.Connecting) return
        scope.launch {
            _state.value = ConnectionState.Connecting("Starting the simulated camera…")
            _state.value = try {
                val cam = openSimulatedCamera(photos.toUInt())
                replace(cam)
                ConnectionState.Connected(cam.info(), cam.photoCount().toInt(), simulated = true)
            } catch (e: CameraException) {
                ConnectionState.Failed(e.sentence)
            }
        }
    }

    fun disconnect() {
        scope.launch {
            replace(null)
            _state.value = ConnectionState.Idle
        }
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

    private var live: LiveSession? = null

    /** Start (or rejoin) remote shooting. The session outlives the screen until [stopRemote]. */
    fun startRemote(): LiveSession {
        live?.let { if (it.status.value !is LiveStatus.Ended) return it }
        return LiveSession(scope) { openSimulatedRemote() }.also {
            live = it
            it.start()
        }
    }

    fun stopRemote() {
        live?.stop()
        live = null
    }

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
}

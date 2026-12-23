package dev.chris.xt200companion.data

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import dev.chris.xt200companion.core.Camera
import dev.chris.xt200companion.core.CameraException
import dev.chris.xt200companion.core.LiveRemote
import dev.chris.xt200companion.core.RemoteEvent
import dev.chris.xt200companion.core.RemoteState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.flow.onSubscription
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/** What the remote screen shows. */
sealed interface LiveStatus {
    data class Starting(val step: String) : LiveStatus
    data object Live : LiveStatus
    data class Ended(val reason: String?) : LiveStatus
}

/**
 * One remote-shooting session: pulls live view frames from the core (which runs the
 * camera's commands and state poll between frames) and publishes them.
 */
class LiveSession(
    private val scope: CoroutineScope,
    private val open: suspend (StepListener) -> LiveRemote,
) {
    private val _status = MutableStateFlow<LiveStatus>(LiveStatus.Starting("Starting live view…"))
    val status: StateFlow<LiveStatus> = _status.asStateFlow()

    private val _frame = MutableStateFlow<ImageBitmap?>(null)
    val frame: StateFlow<ImageBitmap?> = _frame.asStateFlow()

    private val _state = MutableStateFlow<RemoteState?>(null)
    val state: StateFlow<RemoteState?> = _state.asStateFlow()

    private val _events = MutableSharedFlow<RemoteEvent>(extraBufferCapacity = 16, onBufferOverflow = BufferOverflow.DROP_OLDEST)
    val events: SharedFlow<RemoteEvent> = _events.asSharedFlow()

    @Volatile private var remote: LiveRemote? = null
    private var job: Job? = null

    /** Set while leaving for the gallery: the frame loop must not close the session. */
    @Volatile private var handingOff = false

    /** Frames are decoded into a small ring of reused bitmaps: no garbage at 30 fps. */
    private val pool = arrayOfNulls<Bitmap>(3)
    private var next = 0

    fun start() {
        if (job != null) return
        job = scope.launch {
            val progress = StepListener(onStep = { step ->
                if (_status.value is LiveStatus.Starting) _status.value = LiveStatus.Starting(step)
            })
            val r = try {
                open(progress)
            } catch (e: CameraException) {
                _status.value = LiveStatus.Ended(e.sentence)
                return@launch
            } finally {
                progress.close()
            }
            remote = r
            _state.value = r.state()
            _status.value = LiveStatus.Live
            try {
                while (isActive) {
                    val f = r.nextFrame()
                    f.state?.let { _state.value = it }
                    f.events.forEach { _events.tryEmit(it) }
                    decode(f.jpeg)?.let { _frame.value = it }
                }
            } catch (e: CameraException) {
                _status.value = LiveStatus.Ended(e.sentence)
            } finally {
                if (!handingOff) withContext(NonCancellable) { runCatching { r.stop() } }
            }
        }
    }

    fun shoot() = remote?.shoot()

    /** Take a photo and wait for how it went (the timer's shots). */
    suspend fun shootAndWait(): Shot {
        if (_status.value is LiveStatus.Ended) return Shot.Over
        if (_status.value !is LiveStatus.Live || _state.value?.shooting == true) return Shot.Missed
        val result = _events.onSubscription { shoot() }.mapNotNull {
            when (it) {
                RemoteEvent.Shot -> Shot.Taken
                is RemoteEvent.Failed -> Shot.Missed
                RemoteEvent.Shooting -> null
            }
        }
        val ended = _status.filterIsInstance<LiveStatus.Ended>().map { Shot.Over }
        return withTimeoutOrNull(SHOT_TIMEOUT_MS) { merge(result, ended).first() } ?: Shot.Missed
    }

    fun focusAt(x: Float, y: Float) = remote?.focusAt(x, y)
    fun set(code: UShort, value: UInt) = remote?.set(code, value)

    /** Ends remote mode on the camera; safe to call more than once. */
    fun stop() {
        job?.cancel()
        job = null
        if (_status.value !is LiveStatus.Ended) _status.value = LiveStatus.Ended(null)
    }

    /**
     * Leave remote mode but keep the connection, switched to the gallery. Null if
     * the session never went live or has already ended (then it is closed).
     */
    suspend fun handOffToGallery(): Camera? {
        if (_status.value !is LiveStatus.Live) {
            stop()
            return null
        }
        handingOff = true
        job?.cancelAndJoin()
        job = null
        val r = remote ?: return null
        _status.value = LiveStatus.Ended(null)
        return withContext(NonCancellable) {
            try {
                r.openGallery()
            } catch (e: CameraException) {
                runCatching { r.stop() }
                null
            }
        }
    }

    private suspend fun decode(jpeg: ByteArray): ImageBitmap? = withContext(Dispatchers.Default) {
        val slot = next
        next = (next + 1) % pool.size
        val opts = BitmapFactory.Options().apply {
            inMutable = true
            inBitmap = pool[slot]
        }
        val bmp = runCatching { BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size, opts) }.getOrNull()
            ?: BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size) // size changed: fresh bitmap
            ?: return@withContext null
        pool[slot] = bmp
        bmp.asImageBitmap()
    }

    private companion object {
        /** Longer than the camera's longest timed exposure (30 s) and saving it. */
        const val SHOT_TIMEOUT_MS = 90_000L
    }
}

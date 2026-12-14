package dev.chris.xt200companion.link

import android.app.PendingIntent
import android.content.Intent
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import dev.chris.xt200companion.MainActivity
import dev.chris.xt200companion.XtApplication
import dev.chris.xt200companion.data.Diagnostics
import dev.chris.xt200companion.data.TileShot
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch

/**
 * The Bluetooth shutter as a Quick Settings tile: a tap takes one photo. The first
 * tap brings the Bluetooth link up (a few seconds; the camera must be on or wake
 * on a half-press), which then stays up for a few minutes so later taps are
 * instant. The tile says what happened in its subtitle.
 */
class ShutterTileService : TileService() {
    private val cameras get() = (application as XtApplication).cameras
    private var listening: CoroutineScope? = null

    override fun onStartListening() {
        listening?.cancel()
        val scope = MainScope().also { listening = it }
        scope.launch {
            combine(cameras.saved, cameras.bluetoothLinkUp, cameras.tileShutterHeld, step) { saved, up, held, step ->
                show(paired = saved != null, ready = up && held, step = step)
            }.collect {}
        }
    }

    override fun onStopListening() {
        listening?.cancel()
        listening = null
    }

    override fun onClick() {
        if (cameras.saved.value == null) {
            // Nothing to shoot with yet: pairing happens in the app.
            val open = PendingIntent.getActivity(
                this,
                0,
                Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                PendingIntent.FLAG_IMMUTABLE,
            )
            startActivityAndCollapse(open)
            return
        }
        if (shot?.isActive == true) return
        // The shot outlives the panel closing; the tile catches up when shown again.
        shot = app.launch {
            step.value = Step.Connecting
            val done = Step.Done(cameras.tileShot())
            Diagnostics.info("tile", "shot: ${done.result}")
            step.value = done
            // The result shows for a moment, then the tile says whether it's ready.
            app.launch {
                delay(RESULT_SHOWN_MS)
                step.compareAndSet(done, Step.Idle)
            }
        }
    }

    private fun show(paired: Boolean, ready: Boolean, step: Step) {
        val tile = qsTile ?: return
        tile.state = when {
            !paired -> Tile.STATE_INACTIVE
            step == Step.Connecting || ready -> Tile.STATE_ACTIVE
            else -> Tile.STATE_INACTIVE
        }
        tile.subtitle = when {
            !paired -> "Not paired"
            step == Step.Connecting -> "Connecting…"
            step is Step.Done -> when (step.result) {
                TileShot.Taken -> "Photo taken"
                TileShot.NotPaired -> "Not paired"
                TileShot.Busy -> "On Wi-Fi now"
                TileShot.NoAnswer -> "Camera asleep?"
            }
            ready -> "Ready"
            else -> "Tap to shoot"
        }
        tile.stateDescription = tile.subtitle
        tile.updateTile()
    }

    /** What the last tap is doing, or did a moment ago. */
    private sealed interface Step {
        data object Idle : Step
        data object Connecting : Step
        data class Done(val result: TileShot) : Step
    }

    private companion object {
        /** Lives with the process, not the tile: a shot finishes after the panel closes. */
        val app: CoroutineScope = MainScope()
        val step = MutableStateFlow<Step>(Step.Idle)
        var shot: Job? = null
        const val RESULT_SHOWN_MS = 4_000L
    }
}

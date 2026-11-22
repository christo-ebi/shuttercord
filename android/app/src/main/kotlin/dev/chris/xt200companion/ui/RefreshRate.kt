package dev.chris.xt200companion.ui

import android.app.Activity
import android.hardware.display.DisplayManager
import android.view.Display
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import dev.chris.xt200companion.data.Diagnostics

/**
 * Runs the app at the screen's highest refresh rate (90, 120, 144 Hz…) when
 * [smooth] is on. Some phones hold apps at 60 Hz unless the window asks for more.
 * Variable-rate (LTPO) screens still drop the rate while nothing moves.
 * Off, the system decides as it does for any app.
 *
 * Follows the screen: a resolution change or a move to another display picks again.
 */
class RefreshRate(private val activity: Activity) : DefaultLifecycleObserver {
    var smooth: Boolean = true
        set(value) {
            field = value
            apply()
        }

    private val displays = activity.getSystemService(DisplayManager::class.java)
    private var logged: String? = null

    private val listener = object : DisplayManager.DisplayListener {
        override fun onDisplayChanged(displayId: Int) {
            if (displayId == activity.display?.displayId) apply()
        }
        override fun onDisplayAdded(displayId: Int) = Unit
        override fun onDisplayRemoved(displayId: Int) = Unit
    }

    override fun onStart(owner: LifecycleOwner) {
        displays?.registerDisplayListener(listener, null)
        apply()
    }

    override fun onStop(owner: LifecycleOwner) {
        displays?.unregisterDisplayListener(listener)
    }

    private fun apply() {
        val display = activity.display ?: return
        val best = if (smooth) fastestMode(display) else null
        val window = activity.window
        val wanted = best?.modeId ?: 0
        if (window.attributes.preferredDisplayModeId != wanted) {
            window.attributes = window.attributes.also { it.preferredDisplayModeId = wanted }
        }
        // Off: let the system save power by lowering the rate as it sees fit.
        window.isFrameRatePowerSavingsBalanced = !smooth
        val note = "smooth=$smooth · ${display.mode.refreshRate.hz()} now · " +
            "chosen ${best?.refreshRate?.hz() ?: "by system"} · modes ${display.supportedModes.map { it.refreshRate.hz() }.distinct()}"
        if (note != logged) {
            logged = note
            Diagnostics.info("display", note)
        }
    }

    private fun Float.hz() = "${Math.round(this)} Hz"

    companion object {
        /** The fastest mode at the screen's current resolution, if faster than 60 Hz-ish. */
        fun fastestMode(display: Display): Display.Mode? {
            val current = display.mode
            return display.supportedModes
                .filter { it.physicalWidth == current.physicalWidth && it.physicalHeight == current.physicalHeight }
                .maxByOrNull { it.refreshRate }
        }
    }
}

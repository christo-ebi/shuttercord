package dev.chris.xt200companion.data

import android.os.SystemClock
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** What a tap on the shutter does: wait [delaySec], then take [count] photos, one every [everySec]. */
data class TimerPlan(
    val delaySec: Int = 0,
    /** Seconds from one photo to the next; 0 takes a single photo. */
    val everySec: Int = 0,
    /** How many photos with an interval; 0 goes on until stopped. */
    val count: Int = 0,
) {
    val interval get() = everySec > 0

    /** Nothing set: the shutter works as usual. */
    val off get() = delaySec == 0 && !interval

    /** Photos to take; null until stopped. */
    val total: Int? get() = if (!interval) 1 else count.takeIf { it > 0 }
}

/** Which shutter the timer presses. */
enum class TimerTarget { Bluetooth, Remote }

/** What became of one shot. */
enum class Shot {
    Taken,

    /** Not taken (link down, camera busy, no focus); the next one may work. */
    Missed,

    /** The camera is gone for good: no point going on. */
    Over,
}

/** A timer that is running, or how the last one ended. */
data class TimerRun(
    val plan: TimerPlan,
    val target: TimerTarget,
    val taken: Int = 0,
    val missed: Int = 0,
    /** Whole seconds until the next shot; 0 while it is being taken. */
    val secondsLeft: Int = 0,
    val running: Boolean = true,
)

/** "3 of 20 photos, 1 missed". */
fun TimerRun.progressText(): String {
    val total = plan.total
    return when {
        !plan.interval -> if (running) "One photo" else if (taken > 0) "1 photo" else "No photo"
        total != null -> "$taken of $total photos"
        else -> if (taken == 1) "1 photo" else "$taken photos"
    } + if (missed > 0 && plan.interval) ", $missed missed" else ""
}

/**
 * Self-timer and interval shooting. Shots are due at fixed times from the start,
 * so the interval doesn't drift with how long each one takes; a time that passes
 * while a shot is still going is skipped, not caught up on.
 */
class ShotTimer(
    private val scope: CoroutineScope,
    private val now: () -> Long = SystemClock::elapsedRealtime,
    private val fire: suspend (TimerTarget) -> Shot,
) {
    private val _run = MutableStateFlow<TimerRun?>(null)

    /** The running timer, or the last one's result; null before any. */
    val run: StateFlow<TimerRun?> = _run.asStateFlow()

    private var job: Job? = null

    /** Start [plan]; ignored while one runs. */
    fun start(plan: TimerPlan, target: TimerTarget) {
        if (_run.value?.running == true) return
        _run.value = TimerRun(plan, target, secondsLeft = plan.delaySec)
        job = scope.launch {
            shoot(plan, target)
            // Not in a finally: stop() has done it, and a new timer may be running by then.
            finish()
        }
    }

    private suspend fun shoot(plan: TimerPlan, target: TimerTarget) {
        var due = now() + plan.delaySec * 1000L
        var shots = 0
        while (true) {
            countDownTo(due)
            when (fire(target)) {
                Shot.Taken -> _run.update { it?.copy(taken = it.taken + 1) }
                Shot.Missed -> _run.update { it?.copy(missed = it.missed + 1) }
                Shot.Over -> return
            }
            shots++
            if (plan.total?.let { shots >= it } == true) return
            val every = plan.everySec * 1000L
            due += every
            val late = now() - due
            if (late > 0) due += (late + every - 1) / every * every
        }
    }

    private suspend fun countDownTo(due: Long) {
        while (true) {
            val left = due - now()
            if (left <= 0) break
            val seconds = ((left + 999) / 1000).toInt()
            _run.update { it?.copy(secondsLeft = seconds) }
            delay(left - (seconds - 1) * 1000L)
        }
        _run.update { it?.copy(secondsLeft = 0) }
    }

    private fun finish() = _run.update { it?.copy(running = false, secondsLeft = 0) }

    /** Stop now; photos taken so far stay counted in [run]. */
    fun stop() {
        job?.cancel()
        job = null
        finish()
    }

    /** Stop only if it presses [target]. */
    fun stop(target: TimerTarget) {
        if (_run.value?.let { it.running && it.target == target } == true) stop()
    }

    /** Forget the last result. */
    fun clear() {
        if (_run.value?.running != true) _run.value = null
    }
}

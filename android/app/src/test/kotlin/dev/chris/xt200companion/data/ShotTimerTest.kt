package dev.chris.xt200companion.data

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ShotTimerTest {
    /** When each shot started, in virtual ms. */
    private val shots = mutableListOf<Long>()

    private fun TestScope.timer(takes: Long = 0, result: (Int) -> Shot = { Shot.Taken }) =
        ShotTimer(backgroundScope, now = { testScheduler.currentTime }) {
            shots += testScheduler.currentTime
            delay(takes)
            result(shots.size)
        }

    @Test
    fun selfTimerCountsDownAndTakesOne() = runTest {
        val t = timer()
        t.start(TimerPlan(delaySec = 2), TimerTarget.Remote)
        runCurrent()
        assertEquals(2, t.run.value?.secondsLeft)
        advanceTimeBy(1_001)
        assertEquals(1, t.run.value?.secondsLeft)
        advanceTimeBy(10_000)
        assertEquals(listOf(2_000L), shots)
        assertEquals(false, t.run.value?.running)
        assertEquals(1, t.run.value?.taken)
    }

    @Test
    fun intervalKeepsTimeHoweverLongAShotTakes() = runTest {
        val t = timer(takes = 700)
        t.start(TimerPlan(delaySec = 10, everySec = 5, count = 4), TimerTarget.Bluetooth)
        advanceTimeBy(60_000)
        assertEquals(listOf(10_000L, 15_000L, 20_000L, 25_000L), shots)
        assertFalse(t.run.value!!.running)
    }

    @Test
    fun aSlowShotSkipsTimesInsteadOfCatchingUp() = runTest {
        val t = timer(takes = 4_500)
        t.start(TimerPlan(everySec = 2, count = 3), TimerTarget.Remote)
        advanceTimeBy(60_000)
        assertEquals(listOf(0L, 6_000L, 12_000L), shots)
    }

    @Test
    fun missedShotsCountAndGoOnButALostCameraEndsIt() = runTest {
        val t = timer { if (it == 2) Shot.Missed else if (it == 4) Shot.Over else Shot.Taken }
        t.start(TimerPlan(everySec = 5), TimerTarget.Remote)
        advanceTimeBy(120_000)
        val run = t.run.value!!
        assertEquals(4, shots.size)
        assertEquals(2 to 1, run.taken to run.missed)
        assertFalse(run.running)
        assertEquals("2 photos, 1 missed", run.progressText())
    }

    @Test
    fun stopThenStartAtOnceRunsTheNewOne() = runTest {
        val t = timer()
        t.start(TimerPlan(delaySec = 10), TimerTarget.Remote)
        advanceTimeBy(3_000)
        t.stop(TimerTarget.Bluetooth) // the other shutter's: nothing happens
        assertTrue(t.run.value!!.running)
        t.stop()
        assertFalse(t.run.value!!.running)
        t.start(TimerPlan(delaySec = 2), TimerTarget.Bluetooth)
        runCurrent()
        assertTrue(t.run.value!!.running)
        advanceTimeBy(20_000)
        assertEquals(listOf(5_000L), shots)
    }
}

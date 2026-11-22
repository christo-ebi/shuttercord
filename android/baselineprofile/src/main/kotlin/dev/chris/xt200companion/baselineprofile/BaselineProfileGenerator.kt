package dev.chris.xt200companion.baselineprofile

import androidx.benchmark.macro.MacrobenchmarkScope
import androidx.benchmark.macro.junit4.BaselineProfileRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import androidx.test.uiautomator.StaleObjectException
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The paths worth compiling ahead of time: start-up, pairing with the simulated
 * camera, the gallery scrolling, a photo opening, Settings and Remote.
 *
 * Run on an emulator or phone (Android 13+, no root needed):
 * `./gradlew :app:generateReleaseBaselineProfile`. The result lands in
 * `app/src/release/generated/baselineProfiles/` and ships in the APK.
 */
@RunWith(AndroidJUnit4::class)
class BaselineProfileGenerator {
    @get:Rule
    val rule = BaselineProfileRule()

    @Test
    fun generate() = rule.collect(PACKAGE, includeInStartupProfile = true) {
        for (p in PERMISSIONS) device.executeShellCommand("pm grant $PACKAGE $p")
        pressHome()
        startActivityAndWait()
        pairWithSimulatorIfNeeded()
        browseGallery()
        openPhoto()
        visit("Remote")
        visit("Settings")
        scroll(down = true)
        scroll(down = false)
        visit("Home")
    }

    private fun MacrobenchmarkScope.wait(selector: BySelector, ms: Long = 15_000): UiObject2? =
        device.wait(Until.findObject(selector), ms)

    private fun MacrobenchmarkScope.pairWithSimulatorIfNeeded() {
        val explore = wait(By.text("Explore with a simulated camera"), 3_000) ?: return
        explore.click()
        wait(By.text("Start"))?.click()
        wait(By.text("Done"), 30_000)?.click()
        wait(By.res("main-action"))
    }

    /** A destination in the floating bar (which hides while scrolling down). */
    private fun MacrobenchmarkScope.visit(label: String) {
        val item = By.text(label).hasAncestor(By.res("nav-bar"))
        repeat(3) {
            val target = wait(item, 2_000)
            if (target == null) {
                val x = device.displayWidth / 2
                device.swipe(x, device.displayHeight / 3, x, device.displayHeight * 2 / 3, 10)
                return@repeat
            }
            try {
                target.click()
                device.waitForIdle()
                return
            } catch (_: StaleObjectException) {
                // Redrawn under us: look again.
            }
        }
    }

    /** A quick swipe through whatever list is showing. */
    private fun MacrobenchmarkScope.scroll(down: Boolean) {
        val x = device.displayWidth / 2
        val (from, to) = device.displayHeight * 3 / 4 to device.displayHeight / 4
        if (down) device.swipe(x, from, x, to, 8) else device.swipe(x, to, x, from, 8)
        device.waitForIdle()
    }

    private fun MacrobenchmarkScope.browseGallery() {
        visit("Gallery")
        wait(By.res("gallery-connect"), 3_000)?.click()
        wait(By.res("gallery-grid")) ?: return
        wait(By.desc("Photo 1"))
        repeat(3) { scroll(down = true) }
        repeat(3) { scroll(down = false) }
    }

    private fun MacrobenchmarkScope.openPhoto() {
        wait(By.res("thumb-1"))?.click() ?: return
        // The preview loads, then the swipe to the next photo.
        wait(By.textContains("DSCF"), 10_000)
        device.swipe(device.displayWidth * 4 / 5, device.displayHeight / 2, device.displayWidth / 5, device.displayHeight / 2, 12)
        device.waitForIdle()
        device.pressBack()
        device.waitForIdle()
    }

    private companion object {
        const val PACKAGE = "dev.chris.xt200companion"
        val PERMISSIONS = listOf(
            "android.permission.POST_NOTIFICATIONS",
            "android.permission.ACCESS_FINE_LOCATION",
            "android.permission.ACCESS_COARSE_LOCATION",
            "android.permission.BLUETOOTH_CONNECT",
            "android.permission.BLUETOOTH_SCAN",
            "android.permission.NEARBY_WIFI_DEVICES",
        )
    }
}

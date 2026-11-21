package dev.chris.xt200companion

import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.center
import androidx.compose.ui.test.doubleClick
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pinch
import androidx.compose.ui.test.swipeLeft
import androidx.compose.ui.test.performScrollToIndex
import android.provider.MediaStore
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The whole Wi-Fi gallery path against the simulated camera, through the real Rust core. */
@OptIn(ExperimentalTestApi::class)
@RunWith(AndroidJUnit4::class)
class SimulatedCameraTest {
    @get:Rule(order = 0)
    val notifications: GrantPermissionRule = GrantPermissionRule.grant(
        android.Manifest.permission.POST_NOTIFICATIONS,
        android.Manifest.permission.ACCESS_FINE_LOCATION,
        android.Manifest.permission.ACCESS_COARSE_LOCATION,
    )

    @get:Rule(order = 1)
    val rule = createAndroidComposeRule<MainActivity>()

    /** The camera link and pairings outlive an activity, and tests share them: start unpaired. */
    @Before
    fun unpaired() {
        rule.runOnUiThread {
            val cameras = (rule.activity.application as XtApplication).cameras
            cameras.useSimulator(true)
            cameras.setShareLocation(false)
            cameras.forget()
        }
        rule.waitUntilExactlyOneExists(hasText("Explore with a simulated camera"), timeoutMillis = 10_000)
    }

    /** Pair with the simulated camera through the pairing screen. */
    private fun pairSimulated() {
        rule.onNodeWithText("Explore with a simulated camera").performClick()
        rule.waitUntilExactlyOneExists(hasText("Get the camera ready"), timeoutMillis = 5_000)
        rule.onNodeWithText("Start").performClick()
        rule.waitUntilExactlyOneExists(hasText("Paired with X-T200"), timeoutMillis = 20_000)
        rule.onNodeWithText("Done").performClick()
        rule.waitUntilExactlyOneExists(hasText("Gallery"), timeoutMillis = 5_000)
    }

    @Test
    fun pairConnectBrowseAndView() {
        pairSimulated()
        rule.onNodeWithText("Gallery").performClick()
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 1"), timeoutMillis = 10_000)

        // Scroll to the end and back: cancelled thumbnail loads must not break the session.
        rule.onNodeWithTag("gallery-grid").performScrollToIndex(47)
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 48"), timeoutMillis = 10_000)
        rule.onNodeWithTag("gallery-grid").performScrollToIndex(0)
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 1"), timeoutMillis = 10_000)

        rule.onNodeWithTag("thumb-1").performClick()
        rule.waitUntilExactlyOneExists(hasText("DSCF0048.JPG"), timeoutMillis = 10_000)
    }

    /** Remove imported files, as the shell (files from an uninstalled copy are invisible to this one). */
    private fun clearImported() {
        val pictures = MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(
            "content delete --uri $pictures --where substr(relative_path,1,16)='Pictures/X-T200/'",
        ).close()
        Thread.sleep(1_000)
    }

    @Test
    fun selectAndDownload() {
        clearImported()
        pairSimulated()
        rule.onNodeWithText("Gallery").performClick()
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 2"), timeoutMillis = 10_000)
        rule.onNodeWithTag("thumb-1").performTouchInput { longClick() }
        rule.onNodeWithTag("thumb-2").performClick()
        rule.waitUntilExactlyOneExists(hasText("2 selected"), timeoutMillis = 2_000)
        rule.onNodeWithTag("download-selected").performClick()
        rule.waitUntilExactlyOneExists(hasText("2 photos imported"), timeoutMillis = 30_000)
        rule.onNodeWithText("Done").performClick()
        // Back in the gallery, selection cleared.
        rule.waitUntilExactlyOneExists(hasText("Gallery"), timeoutMillis = 5_000)
    }

    @Test
    fun zoomHoldsThePage() {
        pairSimulated()
        rule.onNodeWithText("Gallery").performClick()
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 1"), timeoutMillis = 10_000)
        rule.onNodeWithTag("thumb-1").performClick()
        rule.waitUntilExactlyOneExists(hasText("DSCF0048.JPG"), timeoutMillis = 10_000)

        // Zoomed in, a swipe pans the photo instead of turning the page.
        rule.onNodeWithTag("photo-1").performTouchInput { doubleClick() }
        rule.mainClock.advanceTimeBy(1_000)
        rule.onNodeWithTag("photo-1").performTouchInput { swipeLeft() }
        rule.waitForIdle()
        rule.waitUntilExactlyOneExists(hasText("DSCF0048.JPG"), timeoutMillis = 2_000)

        // Back to 1×, the swipe turns the page.
        rule.onNodeWithTag("photo-1").performTouchInput { doubleClick() }
        rule.mainClock.advanceTimeBy(1_000)
        rule.onNodeWithTag("photo-1").performTouchInput { swipeLeft() }
        rule.waitUntilExactlyOneExists(hasText("DSCF0047.JPG"), timeoutMillis = 5_000)

        // Pinch out works too.
        rule.onNodeWithTag("photo-2").performTouchInput {
            pinch(center - Offset(20f, 0f), center - Offset(200f, 0f), center + Offset(20f, 0f), center + Offset(200f, 0f))
        }
        rule.onNodeWithTag("photo-2").performTouchInput { swipeLeft() }
        rule.waitForIdle()
        rule.waitUntilExactlyOneExists(hasText("DSCF0047.JPG"), timeoutMillis = 2_000)
    }

    @Test
    fun syncTheClock() {
        pairSimulated()
        rule.onNodeWithText("Sync now").performClick()
        rule.waitUntilExactlyOneExists(hasText("Camera clock set from this phone"), timeoutMillis = 30_000)
        rule.waitUntilExactlyOneExists(hasText("Set just now"), timeoutMillis = 2_000)
    }

    /**
     * Share the phone's location (the emulator's GPS fix): the simulated camera asks
     * for it, sharing pauses for a Wi-Fi connection and comes back after it.
     */
    @Test
    fun shareLocation() {
        pairSimulated()
        rule.onNodeWithTag("share-location").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("Sharing · sent just now"), timeoutMillis = 30_000)

        rule.onNodeWithText("Gallery").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 1"), timeoutMillis = 15_000)
        rule.onNodeWithContentDescription("Back").performClick()
        rule.onNodeWithTag("location-status").performScrollTo().assertTextEquals("Paused while the camera is busy")
        rule.onNodeWithText("Disconnect").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("Sharing · sent just now"), timeoutMillis = 30_000)

        rule.onNodeWithTag("share-location").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("Tag new photos with where you took them"), timeoutMillis = 5_000)
    }

    /** Import into MediaStore; a second import finds nothing new. */
    @Test
    fun importTwice() {
        val resolver = rule.activity.contentResolver
        val pictures = MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        // As the shell: earlier runs' files belong to a since-uninstalled copy of the app,
        // which this install may neither see nor delete.
        InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(
            // No spaces: the command is split on whitespace, without a shell to honour quotes.
            "content delete --uri $pictures --where substr(relative_path,1,16)='Pictures/X-T200/'",
        ).close()
        Thread.sleep(1_000)

        pairSimulated()
        rule.onNodeWithText("Import new photos").performClick()
        rule.waitUntilExactlyOneExists(hasText("48 photos imported"), timeoutMillis = 60_000)
        val saved = resolver.query(
            pictures, null, "${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ?", arrayOf("Pictures/X-T200/%"), null,
        )!!.use { it.count }
        assertEquals(48, saved)
        rule.onNodeWithText("Done").performClick()

        rule.waitUntilExactlyOneExists(hasText("Import new photos"), timeoutMillis = 5_000)
        rule.onNodeWithText("Import new photos").performClick()
        rule.waitUntilExactlyOneExists(hasText("Nothing new to import"), timeoutMillis = 60_000)
        rule.waitUntilExactlyOneExists(hasText("48 photos were already on this phone."), timeoutMillis = 1_000)
    }

    @Test
    fun remoteFocusShootAndSet() {
        pairSimulated()
        rule.onNodeWithText("Remote").performClick()
        rule.waitUntilExactlyOneExists(hasText("PROVIA", substring = true), timeoutMillis = 15_000)

        rule.onNodeWithTag("shutter").performClick()
        rule.waitUntilExactlyOneExists(hasText("Photo saved on the card"), timeoutMillis = 15_000)
        rule.waitUntilExactlyOneExists(hasText("1375"), timeoutMillis = 5_000)

        rule.onNodeWithContentDescription("Settings").performClick()
        rule.waitUntilAtLeastOneExists(hasText("Velvia / Vivid"), timeoutMillis = 5_000)
        rule.onNodeWithText("Velvia / Vivid").performClick()
        rule.waitUntilExactlyOneExists(
            hasTestTag("readout") and hasText("Velvia", substring = true),
            timeoutMillis = 5_000,
        )

        // Leaving keeps the connection, switched to the gallery.
        rule.onNodeWithContentDescription("Back").performClick()
        rule.waitUntilExactlyOneExists(hasText("Disconnect"), timeoutMillis = 10_000)
        rule.onNodeWithText("Gallery").performClick()
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 1"), timeoutMillis = 10_000)
    }
}

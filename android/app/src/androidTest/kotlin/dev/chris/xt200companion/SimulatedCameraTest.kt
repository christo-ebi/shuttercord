package dev.chris.xt200companion

import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The whole Wi-Fi gallery path against the simulated camera, through the real Rust core. */
@OptIn(ExperimentalTestApi::class)
@RunWith(AndroidJUnit4::class)
class SimulatedCameraTest {
    @get:Rule val rule = createAndroidComposeRule<MainActivity>()

    /** The camera link lives as long as the process, which tests share: start disconnected. */
    @Before
    fun disconnect() {
        rule.runOnUiThread { (rule.activity.application as XtApplication).cameras.disconnect() }
        rule.waitUntilExactlyOneExists(hasText("Explore with a simulated camera"), timeoutMillis = 10_000)
    }

    @Test
    fun connectBrowseAndView() {
        rule.onNodeWithText("Explore with a simulated camera").performClick()
        rule.waitUntilExactlyOneExists(hasText("48 photos · firmware 1.16"), timeoutMillis = 10_000)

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

    @Test
    fun remoteFocusShootAndSet() {
        rule.onNodeWithText("Explore with a simulated camera").performClick()
        rule.waitUntilExactlyOneExists(hasText("Remote"), timeoutMillis = 10_000)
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
    }
}

package dev.chris.xt200companion

import androidx.compose.ui.unit.dp
import androidx.compose.ui.test.junit4.accessibility.enableAccessibilityChecks
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.hasAnyAncestor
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
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pinch
import androidx.compose.ui.test.swipeLeft
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performScrollToIndex
import android.content.pm.ActivityInfo
import android.provider.MediaStore
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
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

    /** Runs a shell command and waits until it has finished (closing its output early wouldn't). */
    private fun shell(command: String): String =
        InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(command)
            .let { android.os.ParcelFileDescriptor.AutoCloseInputStream(it).bufferedReader().use { r -> r.readText() } }

    /** The camera link and pairings outlive an activity, and tests share them: start unpaired. */
    @Before
    fun unpaired() {
        rule.runOnUiThread {
            val cameras = (rule.activity.application as XtApplication).cameras
            cameras.useSimulator(true)
            cameras.setShareLocation(false)
            cameras.forget()
            cameras.forgetImported()
            cameras.setTimerPlan(dev.chris.xt200companion.data.TimerPlan())
            dev.chris.xt200companion.core.setSimulatedFault(dev.chris.xt200companion.core.SimulatedFault.None)
            val app = rule.activity.application as XtApplication
            app.settings.update { it.copy(mode = dev.chris.xt200companion.data.ThemeMode.System, smoothMotion = true) }
            app.settings.updateSaving { dev.chris.xt200companion.data.Saving() }
        }
        rule.waitUntilExactlyOneExists(hasText("Explore with a simulated camera"), timeoutMillis = 10_000)
        // Every screen the tests reach is checked for labels, contrast and the like.
        // Touch-target sizes are left to [touchTargets]: this scanner measures only the
        // visible part of an element, so a row half scrolled off screen looks tiny.
        rule.enableAccessibilityChecks(
            com.google.android.apps.common.testing.accessibility.framework.integrations.espresso.AccessibilityValidator()
                .setRunChecksFromRootView(true)
                .setSuppressingResultMatcher(
                    com.google.android.apps.common.testing.accessibility.framework.AccessibilityCheckResultUtils.matchesChecks(
                        org.hamcrest.CoreMatchers.equalTo(
                            com.google.android.apps.common.testing.accessibility.framework.checks.TouchTargetSizeCheck::class.java,
                        ),
                    ),
                ),
        )
    }

    /** Pair with the simulated camera through the pairing screen. */
    private fun pairSimulated() {
        rule.onNodeWithText("Explore with a simulated camera").performClick()
        rule.waitUntilExactlyOneExists(hasText("Get the camera ready"), timeoutMillis = 5_000)
        rule.onNodeWithText("Start").performClick()
        rule.waitUntilExactlyOneExists(hasText("Paired with X-T200"), timeoutMillis = 20_000)
        rule.onNodeWithText("Done").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("main-action"), timeoutMillis = 5_000)
    }

    /** A destination in the floating navigation bar. */
    private fun tab(label: String) {
        // The bar hides while scrolling down; a swipe back up brings it back.
        if (rule.onAllNodes(hasTestTag("nav-bar")).fetchSemanticsNodes().isEmpty()) {
            rule.onRoot().performTouchInput { swipeDown() }
            rule.waitUntilExactlyOneExists(hasTestTag("nav-bar"), timeoutMillis = 3_000)
        }
        rule.onNode(hasText(label) and hasAnyAncestor(hasTestTag("nav-bar"))).performClick()
    }

    /** The Gallery tab, connecting over (simulated) Wi-Fi if needed. */
    private fun openGallery() {
        tab("Gallery")
        rule.waitUntilAtLeastOneExists(hasTestTag("gallery-connect") or hasContentDescription("Photo 1"), timeoutMillis = 5_000)
        if (rule.onAllNodes(hasTestTag("gallery-connect")).fetchSemanticsNodes().isNotEmpty()) {
            rule.onNodeWithTag("gallery-connect").performClick()
        }
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 1"), timeoutMillis = 15_000)
    }

    @Test
    fun pairConnectBrowseAndView() {
        pairSimulated()
        openGallery()

        // Scroll to the end and back: cancelled thumbnail loads must not break the session.
        rule.onNodeWithTag("gallery-grid").performScrollToIndex(47)
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 48"), timeoutMillis = 10_000)
        rule.onNodeWithTag("gallery-grid").performScrollToIndex(0)
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 1"), timeoutMillis = 10_000)

        rule.onNodeWithTag("thumb-1").performClick()
        rule.waitUntilExactlyOneExists(hasText("DSCF0048.JPG"), timeoutMillis = 10_000)
        // Its film simulation, from Fujifilm's maker notes.
        rule.waitUntilExactlyOneExists(hasTestTag("film-simulation") and hasText("Classic Chrome"), timeoutMillis = 10_000)
    }

    /** Remove imported files, as the shell (files from an uninstalled copy are invisible to this one). */
    private fun clearImported() {
        val pictures = MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        shell(
            "content delete --uri $pictures --where substr(relative_path,1,16)='Pictures/X-T200/'",
        )
        shell(
            "content delete --uri $pictures --where substr(relative_path,1,12)='DCIM/X-T200/'",
        )
        val movies = MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        shell(
            "content delete --uri $movies --where substr(relative_path,1,14)='Movies/X-T200/'",
        )
        Thread.sleep(1_000)
    }

    @Test
    fun selectAndDownload() {
        clearImported()
        pairSimulated()
        openGallery()
        rule.onNodeWithTag("thumb-1").performTouchInput { longClick() }
        rule.onNodeWithTag("thumb-2").performClick()
        rule.waitUntilExactlyOneExists(hasText("2 selected"), timeoutMillis = 2_000)
        rule.onNodeWithTag("download-selected").performClick()
        rule.waitUntilExactlyOneExists(hasText("2 photos imported"), timeoutMillis = 30_000)
        rule.onNodeWithText("Done").performClick()
        // Back in the gallery, selection cleared.
        rule.waitUntilExactlyOneExists(hasTestTag("gallery-grid"), timeoutMillis = 5_000)
        assert(rule.onAllNodes(hasText("2 selected")).fetchSemanticsNodes().isEmpty())
    }

    @Test
    fun zoomHoldsThePage() {
        pairSimulated()
        openGallery()
        rule.onNodeWithTag("thumb-1").performClick()
        rule.waitUntilExactlyOneExists(hasText("DSCF0048.JPG"), timeoutMillis = 10_000)

        // Zoomed in (the details hide), a swipe pans the photo instead of turning the page.
        rule.onNodeWithTag("photo-1").performTouchInput { doubleClick() }
        rule.mainClock.advanceTimeBy(1_000)
        rule.onNodeWithTag("photo-1").performTouchInput { swipeLeft() }
        rule.waitForIdle()
        rule.onNodeWithTag("photo-1").assertIsDisplayed()
        rule.onNodeWithTag("photo-2").assertIsNotDisplayed()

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
        rule.onNodeWithTag("photo-2").assertIsDisplayed()
        rule.onNodeWithTag("photo-3").assertIsNotDisplayed()
    }

    @Test
    fun syncTheClock() {
        pairSimulated()
        rule.onNodeWithText("Sync now").performScrollTo().performClick()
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

        openGallery()
        tab("Home")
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
        shell(
            // No spaces: the command is split on whitespace, without a shell to honour quotes.
            "content delete --uri $pictures --where substr(relative_path,1,16)='Pictures/X-T200/'",
        )
        Thread.sleep(1_000)

        pairSimulated()
        rule.onNodeWithText("Import new photos").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("48 photos imported"), timeoutMillis = 60_000)
        val saved = resolver.query(
            pictures, null, "${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ?", arrayOf("Pictures/X-T200/%"), null,
        )!!.use { it.count }
        assertEquals(48, saved)
        rule.onNodeWithText("Done").performClick()

        rule.waitUntilExactlyOneExists(hasText("Import new photos"), timeoutMillis = 5_000)
        rule.onNodeWithText("Import new photos").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("Nothing new to import"), timeoutMillis = 60_000)
        rule.waitUntilExactlyOneExists(hasText("48 photos were already on this phone."), timeoutMillis = 1_000)
    }

    /** Rotating (or any other recreation) mid-import and mid-viewing loses nothing. */
    @Test
    fun recreatedMidImportAndViewing() {
        val pictures = MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        shell(
            "content delete --uri $pictures --where substr(relative_path,1,16)='Pictures/X-T200/'",
        )
        Thread.sleep(1_000)
        pairSimulated()
        rule.onNodeWithText("Import new photos").performScrollTo().performClick()
        repeat(2) {
            rule.activityRule.scenario.recreate()
            rule.waitForIdle()
        }
        rule.waitUntilExactlyOneExists(hasText("48 photos imported"), timeoutMillis = 60_000)
        rule.onNodeWithText("Done").performClick()

        openGallery()
        rule.onNodeWithTag("thumb-3").performClick()
        rule.waitUntilExactlyOneExists(hasText("DSCF0046.JPG"), timeoutMillis = 10_000)
        rule.activityRule.scenario.recreate()
        rule.waitUntilExactlyOneExists(hasText("DSCF0046.JPG"), timeoutMillis = 10_000)
    }

    @Test
    fun smoothMotionSwitch() {
        tab("Settings")
        rule.onNodeWithTag("smooth-motion").performScrollTo().performClick()
        val app = rule.activity.application as XtApplication
        rule.waitUntil(3_000) { !app.settings.appearance.value.smoothMotion }
        rule.onNodeWithTag("smooth-motion").performClick()
        rule.waitUntil(3_000) { app.settings.appearance.value.smoothMotion }
    }

    @Test
    fun remoteFocusShootAndSet() {
        pairSimulated()
        tab("Remote")
        rule.waitUntilExactlyOneExists(hasText("PROVIA", substring = true), timeoutMillis = 15_000)

        rule.onNodeWithTag("shutter").performClick()
        rule.waitUntilExactlyOneExists(hasText("Photo saved on the card"), timeoutMillis = 15_000)
        rule.waitUntilExactlyOneExists(hasText("1375 left"), timeoutMillis = 5_000)

        rule.onNodeWithContentDescription("Settings").performClick()
        rule.waitUntilAtLeastOneExists(hasText("Velvia / Vivid"), timeoutMillis = 5_000)
        rule.onNodeWithText("Velvia / Vivid").performClick()
        rule.waitUntilExactlyOneExists(
            hasTestTag("readout") and hasText("Velvia", substring = true),
            timeoutMillis = 5_000,
        )

        // A choice far along its row (ISO 12800): reopened, the row starts at it.
        rule.onNodeWithTag("control-${0xD02A}").performScrollToNode(hasText("12800"))
        rule.onNodeWithText("12800").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("readout") and hasText("ISO 12800", substring = true), timeoutMillis = 5_000)
        rule.onNodeWithContentDescription("Close sheet", useUnmergedTree = true).performClick()
        rule.waitUntilDoesNotExist(hasText("Velvia / Vivid"), timeoutMillis = 5_000)
        rule.onNodeWithContentDescription("Settings").performClick()
        rule.waitUntilAtLeastOneExists(hasText("12800"), timeoutMillis = 5_000)
        rule.onNodeWithText("12800").assertIsDisplayed().assertIsSelected()
        rule.onNodeWithContentDescription("Close sheet", useUnmergedTree = true).performClick()
        rule.waitUntilDoesNotExist(hasText("Velvia / Vivid"), timeoutMillis = 5_000)

        // Leaving keeps the connection, switched to the gallery.
        rule.onNodeWithContentDescription("Back").performClick()
        rule.waitUntilExactlyOneExists(hasText("Disconnect"), timeoutMillis = 10_000)
        tab("Gallery")
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 1"), timeoutMillis = 10_000)
    }

    /** Over the (simulated) USB cable: the card is listed newest first, and imports work. */
    @Test
    fun usbImport() {
        clearImported()
        pairSimulated()
        rule.onNodeWithTag("connect-usb").performClick()
        // Connecting by USB opens the gallery.
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 1"), timeoutMillis = 15_000)
        rule.waitUntilExactlyOneExists(hasText("USB", substring = true) and hasText("files", substring = true), timeoutMillis = 5_000)
        rule.onNodeWithTag("thumb-1").performTouchInput { longClick() }
        rule.onNodeWithTag("download-selected").performClick()
        rule.waitUntilExactlyOneExists(hasText("1 photo imported"), timeoutMillis = 30_000)
    }

    /** The Black theme for OLED screens, and saving to the camera folder (DCIM). */
    @Test
    fun blackThemeAndCameraFolder() {
        clearImported()
        pairSimulated()
        tab("Settings")
        rule.onNodeWithTag("theme-black").performClick()
        val app = rule.activity.application as XtApplication
        rule.waitUntil(2_000) { app.settings.appearance.value.mode == dev.chris.xt200companion.data.ThemeMode.Black }

        // Scrolling to a row further down first brings this one clear of the floating bottom bar.
        rule.onNodeWithTag("forget-imported").performScrollTo()
        rule.onNodeWithTag("save-photos").performClick()
        rule.onNodeWithTag("choice-Camera folder").performClick()
        rule.waitUntilAtLeastOneExists(hasText("DCIM/X-T200/${java.time.LocalDate.now()}", substring = true), timeoutMillis = 3_000)

        openGallery()
        rule.onNodeWithTag("thumb-1").performTouchInput { longClick() }
        rule.onNodeWithTag("download-selected").performClick()
        rule.waitUntilExactlyOneExists(hasText("1 photo imported"), timeoutMillis = 30_000)
        val pictures = MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        val inDcim = rule.activity.contentResolver.query(
            pictures, null, "${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ?", arrayOf("DCIM/X-T200/%"), null,
        )!!.use { it.count }
        assertEquals(1, inDcim)
    }

    /** Each app icon is a launcher entry of its own: a new one takes over when the user leaves, and only then. */
    @Test
    fun changeTheAppIcon() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        fun entries() = context.packageManager.queryIntentActivities(
            android.content.Intent(android.content.Intent.ACTION_MAIN)
                .addCategory(android.content.Intent.CATEGORY_LAUNCHER).setPackage(context.packageName),
            0,
        ).map { it.activityInfo.name.substringAfterLast('.') }
        assertEquals(listOf("IconTwoTone"), entries())
        try {
            for ((choice, entry) in listOf("OneLine" to "IconOneLine", "TwoTone" to "IconTwoTone")) {
                val before = entries()
                tab("Settings")
                rule.onNodeWithTag("app-icon-$choice").performScrollTo().performClick().assertIsSelected()
                assertEquals(before, entries())
                rule.activityRule.scenario.moveToState(androidx.lifecycle.Lifecycle.State.CREATED)
                rule.waitUntil(5_000) { entries() == listOf(entry) }
                rule.activityRule.scenario.moveToState(androidx.lifecycle.Lifecycle.State.RESUMED)
                rule.onNodeWithTag("app-icon-$choice").assertIsSelected()
            }
        } finally {
            (context.applicationContext as XtApplication).settings.setIcon(dev.chris.xt200companion.data.AppIcon.TwoTone)
            shell("pm default-state ${context.packageName}/dev.chris.xt200companion.IconTwoTone")
            shell("pm default-state ${context.packageName}/dev.chris.xt200companion.IconOneLine")
        }
    }

    /** The diagnostics report holds the core's log and the app's state changes. */
    @Test
    fun diagnosticsReport() {
        pairSimulated()
        openGallery()
        val context = rule.activity
        val report = dev.chris.xt200companion.data.Diagnostics.report(context, listOf("Test: yes")).readText()
        assert("ShutterCord diagnostics" in report)
        assert("Test: yes" in report)
        assert("diagnostics log started" in report) { report.takeLast(2000) }
        assert("connected over Wi-Fi" in report) { report.takeLast(2000) }
        // The core's own steps (fx_flow / fx_ffi) are in there too.
        assert("fx_" in report) { report.takeLast(2000) }
    }

    /**
     * The import history: after saving two photos the gallery shows the rest as new,
     * and "Import new" skips the two even once they are deleted from the phone.
     */
    @Test
    fun importHistorySkipsDeletedFiles() {
        clearImported()
        pairSimulated()
        openGallery()
        rule.waitUntilExactlyOneExists(hasText("New · 48"), timeoutMillis = 15_000)
        rule.onNodeWithTag("thumb-1").performTouchInput { longClick() }
        rule.onNodeWithTag("thumb-2").performClick()
        rule.onNodeWithTag("download-selected").performClick()
        rule.waitUntilExactlyOneExists(hasText("2 photos imported"), timeoutMillis = 30_000)
        rule.onNodeWithText("Done").performClick()
        rule.waitUntilExactlyOneExists(hasText("New · 46"), timeoutMillis = 5_000)
        rule.onNodeWithTag("filter-new").performClick()
        rule.onNodeWithTag("thumb-1").assertDoesNotExist()
        rule.onNodeWithTag("thumb-3").assertExists()

        clearImported() // the user deletes them from the phone
        tab("Home")
        rule.waitUntilExactlyOneExists(hasText("46 new"), timeoutMillis = 5_000)
        rule.onNodeWithText("Import new photos").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("46 photos imported"), timeoutMillis = 60_000)
    }

    /** The link drops mid-import: whole files are kept, reconnecting finishes the job. */
    @Test
    fun importSurvivesADroppedLink() {
        clearImported()
        pairSimulated()
        dev.chris.xt200companion.core.setSimulatedFault(dev.chris.xt200companion.core.SimulatedFault.DropDuringImport(5u))
        rule.onNodeWithText("Import new photos").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("Import interrupted"), timeoutMillis = 60_000)
        rule.waitUntilExactlyOneExists(hasText("4 photos were saved before that.", substring = true), timeoutMillis = 2_000)
        rule.onNodeWithText("Done").performClick()
        rule.waitUntilExactlyOneExists(hasText("Not connected"), timeoutMillis = 5_000)

        rule.onNodeWithTag("main-action").performClick()
        rule.waitUntilExactlyOneExists(hasText("Open gallery"), timeoutMillis = 15_000)
        rule.onNodeWithText("Import new photos").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("44 photos imported"), timeoutMillis = 60_000)
    }

    /** The camera freezes mid-import: the import ends with an error instead of hanging. */
    @Test
    fun importEndsWhenTheCameraFreezes() {
        clearImported()
        pairSimulated()
        dev.chris.xt200companion.core.setSimulatedFault(dev.chris.xt200companion.core.SimulatedFault.FreezeDuringImport(3u))
        rule.onNodeWithText("Import new photos").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("Import interrupted"), timeoutMillis = 60_000)
        rule.onNodeWithText("Done").performClick()
        rule.onNodeWithTag("main-action").performClick()
        rule.waitUntilExactlyOneExists(hasText("Open gallery"), timeoutMillis = 15_000)
    }

    /** The camera's Bluetooth is busy (as right after Wi-Fi): clock sync and connect retry by themselves. */
    @Test
    fun busyBluetoothIsRetried() {
        pairSimulated()
        val cameras = (rule.activity.application as XtApplication).cameras
        cameras.simulateBluetoothBusy(1)
        rule.onNodeWithText("Sync now").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("Camera clock set from this phone"), timeoutMillis = 30_000)
        cameras.simulateBluetoothBusy(1)
        rule.onNodeWithTag("main-action").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("Open gallery"), timeoutMillis = 30_000)
    }

    /** A portrait photo stands upright: the viewer gives its size the upright way round. */
    @Test
    fun portraitPhotoIsUpright() {
        pairSimulated()
        openGallery()
        // DSCF0048 is one of the simulator's upright photos (EXIF orientation 6, 960 × 640 stored).
        rule.onNodeWithTag("thumb-1").performClick()
        rule.waitUntilExactlyOneExists(hasText("640 × 960", substring = true), timeoutMillis = 10_000)
        // Zoomed in and held: the original loads for full detail; the page stays put.
        rule.onNodeWithTag("photo-1").performTouchInput { doubleClick() }
        rule.mainClock.advanceTimeBy(1_500)
        rule.waitForIdle()
        Thread.sleep(2_000)
        rule.onNodeWithTag("photo-1").assertIsDisplayed()
        rule.onNodeWithTag("photo-1").performTouchInput { doubleClick() }
        rule.waitUntilExactlyOneExists(hasText("640 × 960", substring = true), timeoutMillis = 5_000)
    }

    /** Videos and RAW files are marked in the grid; scrolled down, a day header stays at the top. */
    @Test
    fun badgesAndPinnedDayHeader() {
        pairSimulated()
        rule.onNodeWithTag("connect-usb").performClick()
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 1"), timeoutMillis = 15_000)
        // The video and the RAW file are the newest-or-oldest files: filter to them.
        // The filters for videos and RAW appear once the card is described.
        rule.waitUntil(15_000) {
            rule.onAllNodesWithText("RAW", useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
        }
        rule.onNodeWithText("Videos", useUnmergedTree = true).performScrollTo().performClick()
        rule.waitUntilAtLeastOneExists(hasContentDescription("Video"), timeoutMillis = 10_000)
        rule.onNodeWithText("RAW", useUnmergedTree = true).performScrollTo().performClick()
        rule.waitUntilAtLeastOneExists(hasText("RAF"), timeoutMillis = 10_000)
        rule.onNodeWithText("All", useUnmergedTree = true).performScrollTo().performClick()

        rule.onNodeWithTag("gallery-grid").performScrollToNode(hasTestTag("thumb-40"))
        rule.waitForIdle()
        // The title is gone, but the day being scrolled through is still labelled.
        assert(rule.onAllNodes(hasText("Gallery")).fetchSemanticsNodes().isEmpty())
        assert(rule.onAllNodes(hasText(" Oct", substring = true)).fetchSemanticsNodes().isNotEmpty())
    }

    /**
     * A movie: its length on the thumbnail and in the viewer, no zoom; saved to the
     * phone, it plays in the viewer from the phone's copy.
     */
    @Test
    fun movieLengthSaveAndPlay() {
        clearImported()
        pairSimulated()
        rule.onNodeWithTag("connect-usb").performClick()
        rule.waitUntilExactlyOneExists(hasContentDescription("Photo 1"), timeoutMillis = 15_000)
        rule.waitUntil(15_000) {
            rule.onAllNodesWithText("Videos", useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
        }
        rule.onNodeWithText("Videos", useUnmergedTree = true).performScrollTo().performClick()
        // The simulated movie is 3 s long; the length comes from its header on the card.
        rule.waitUntilExactlyOneExists(hasText("0:03"), timeoutMillis = 10_000)
        rule.onNodeWithText("0:03").performClick()
        rule.waitUntilExactlyOneExists(hasText("save it to the phone to play", substring = true), timeoutMillis = 10_000)
        rule.onNode(hasText("Video · 0:03", substring = true)).assertIsDisplayed()

        rule.onNodeWithText("Save to phone").performClick()
        rule.waitUntilExactlyOneExists(hasText("1 video imported"), timeoutMillis = 30_000)
        rule.onNodeWithText("Done").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("play-movie"), timeoutMillis = 10_000)
        rule.onNodeWithText("Play · 0:03").assertIsDisplayed()
        rule.onNodeWithTag("play-movie").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("movie-player"), timeoutMillis = 5_000)
        // It plays: the position moves on.
        rule.waitUntil(10_000) {
            rule.onAllNodes(hasTestTag("movie-position") and (hasText("0:01") or hasText("0:02") or hasText("0:03")))
                .fetchSemanticsNodes().isNotEmpty()
        }
        // Turning the phone keeps it playing, from where it was.
        try {
            rule.runOnUiThread { rule.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE }
            rule.waitUntil(10_000) {
                rule.onRoot().fetchSemanticsNode().size.let { it.width > it.height }
            }
            rule.waitUntilExactlyOneExists(hasTestTag("movie-player"), timeoutMillis = 10_000)
            rule.onNode(hasTestTag("movie-position") and hasText("0:00")).assertDoesNotExist()
        } finally {
            rule.runOnUiThread { rule.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED }
        }
        rule.waitUntilExactlyOneExists(hasTestTag("movie-player"), timeoutMillis = 10_000)
        rule.onNodeWithContentDescription("Close video").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("play-movie"), timeoutMillis = 5_000)
    }

    /** A photo on the phone shares through Android's share sheet and deletes after Android asks. */
    @Test
    fun shareAndDeleteSavedCopy() {
        clearImported()
        pairSimulated()
        openGallery()
        rule.onNodeWithTag("thumb-1").performClick()
        rule.waitUntilExactlyOneExists(hasText("DSCF0048.JPG"), timeoutMillis = 10_000)
        rule.onNodeWithText("Save to phone").performClick()
        rule.waitUntilExactlyOneExists(hasText("1 photo imported"), timeoutMillis = 30_000)
        rule.onNodeWithText("Done").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("share-copy"), timeoutMillis = 10_000)
        rule.onNodeWithText("Save to phone").assertDoesNotExist()

        val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
        rule.onNodeWithTag("share-copy").performClick()
        // Android's share sheet opens (outside the app); leave it.
        assert(device.wait(Until.hasObject(By.pkg(java.util.regex.Pattern.compile(".*intentresolver|android"))), 10_000))
        device.pressBack()
        rule.waitUntilExactlyOneExists(hasTestTag("delete-copy"), timeoutMillis = 10_000)

        rule.onNodeWithTag("delete-copy").performClick()
        // Android asks before an app deletes a shared photo.
        val allow = device.wait(Until.findObject(By.text(java.util.regex.Pattern.compile("(?i)allow|delete|move to trash"))), 10_000)
        assert(allow != null) { "no delete confirmation" }
        allow.click()
        rule.waitUntilExactlyOneExists(hasText("Save to phone"), timeoutMillis = 10_000)
        val pictures = MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        val out = shell(
            "content query --uri $pictures --projection _display_name",
        )
        assert("DSCF0048.JPG" !in out) { out }
    }

    /**
     * A copy saved before a reinstall is hidden from the app: saving again finds it
     * already there; allowing access to photos shows it again and rebuilds the
     * import history from what's on the phone.
     */
    @Test
    fun earlierCopiesAfterAReinstall() {
        clearImported()
        pairSimulated()
        openGallery()
        rule.onNodeWithTag("thumb-1").performClick()
        rule.waitUntilExactlyOneExists(hasText("DSCF0048.JPG"), timeoutMillis = 10_000)
        rule.onNodeWithText("Save to phone").performClick()
        rule.waitUntilExactlyOneExists(hasText("1 photo imported"), timeoutMillis = 30_000)
        rule.onNodeWithText("Done").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("share-copy"), timeoutMillis = 10_000)

        // "Reinstall": the copy now belongs to an app that's gone; the history is empty.
        val pictures = MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        shell(
            "content update --uri $pictures --bind owner_package_name:s:com.example.gone --where _display_name='DSCF0048.JPG'",
        )
        val app = rule.activity.application as XtApplication
        rule.runOnUiThread { app.cameras.forgetImported() }
        rule.onNodeWithContentDescription("Back").performClick()
        rule.onNodeWithTag("thumb-1").performClick()
        rule.waitUntilExactlyOneExists(hasText("Save to phone"), timeoutMillis = 10_000)

        rule.onNodeWithText("Save to phone").performClick()
        rule.waitUntilExactlyOneExists(hasText("Nothing new to import"), timeoutMillis = 30_000)
        rule.onNode(hasText("before the app was reinstalled", substring = true)).assertExists()
        rule.onNodeWithTag("allow-media-access").performScrollTo().performClick()
        val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
        val allowAll = By.text(java.util.regex.Pattern.compile("(?i)allow all"))
        assert(device.wait(Until.hasObject(allowAll), 10_000)) { "no permission dialog" }
        // Android drops a tap while the dialog is still sliding in: tap until it's gone.
        for (attempt in 1..5) {
            val button = device.findObject(allowAll) ?: break
            runCatching { button.click() } // gone meanwhile
            if (device.wait(Until.gone(allowAll), 2_000)) break
        }
        rule.waitUntil(10_000) { app.cameras.mediaAccess.value == dev.chris.xt200companion.data.MediaAccess.All }
        rule.waitUntilDoesNotExist(hasTestTag("allow-media-access"), timeoutMillis = 5_000)
        // Rebuilt from the phone's folders.
        rule.waitUntil(10_000) { app.cameras.imported.value.size >= 1 }
        rule.onNodeWithText("Done").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("share-copy"), timeoutMillis = 10_000)
    }

    /**
     * The Quick Settings tile takes a photo over Bluetooth with the app in the
     * background: it brings the link up, presses, and keeps it a while.
     */
    @Test
    fun quickSettingsShutter() {
        pairSimulated()
        val app = rule.activity.application as XtApplication
        val logs = java.io.File(app.filesDir, "logs")
        fun shots() = logs.listFiles().orEmpty().sumOf { f -> f.readLines().count { "shot: Taken" in it } }
        val before = shots()
        val tile = "${app.packageName}/.link.ShutterTileService"
        val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
        device.executeShellCommand("cmd statusbar add-tile $tile")
        try {
            device.pressHome()
            device.executeShellCommand("cmd statusbar click-tile $tile")
            val deadline = System.currentTimeMillis() + 30_000
            while (shots() == before && System.currentTimeMillis() < deadline) Thread.sleep(250)
            assertEquals(before + 1, shots())
            // The link stays up for the next tap, held by the foreground service.
            assert(app.cameras.tileShutterHeld.value)
            assert(app.cameras.link.value?.shutterOnly == true) { "${app.cameras.link.value}" }
        } finally {
            device.executeShellCommand("cmd statusbar remove-tile $tile")
            device.executeShellCommand("cmd statusbar collapse")
            rule.runOnUiThread { app.cameras.releaseTileShutter() }
        }
    }

    /** Phone-sized photos: the camera's smaller copy, saved under its own name. */
    @Test
    fun phoneSizedDownload() {
        clearImported()
        rule.runOnUiThread {
            (rule.activity.application as XtApplication).settings.updateSaving {
                it.copy(photoSize = dev.chris.xt200companion.data.PhotoSize.PhoneSized)
            }
        }
        pairSimulated()
        openGallery()
        rule.onNodeWithTag("thumb-2").performTouchInput { longClick() }
        rule.onNodeWithTag("download-selected").performClick()
        rule.waitUntilExactlyOneExists(hasText("1 photo imported"), timeoutMillis = 30_000)
        val pictures = MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        val out = shell(
            "content query --uri $pictures --projection _display_name",
        )
        assert("_display_name=DSCF0047_S.JPG" in out) { out }
        // Not the original under the camera's name.
        assert(!Regex("_display_name=DSCF0047\\.JPG\\b").containsMatchIn(out)) { out }
    }

    /**
     * The Bluetooth shutter: focus and a press go over the Bluetooth link, which the
     * screen keeps up even with location sharing off (and sends no location then).
     */
    @Test
    fun bluetoothShutter() {
        pairSimulated()
        rule.onNodeWithTag("open-shutter").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("Connected · aim the camera and press"), timeoutMillis = 30_000)
        rule.onNodeWithTag("bt-focus").performClick()
        rule.onNodeWithTag("bt-shutter").performClick()
        rule.waitUntilExactlyOneExists(hasText("1 press sent"), timeoutMillis = 5_000)
        rule.onNodeWithContentDescription("Back").performClick()
        // Sharing stays off; the link lets go so Wi-Fi can connect.
        rule.onNodeWithTag("location-status").performScrollTo().assertTextEquals("Tag new photos with where you took them")
        openGallery()
    }

    /** Choose the self-timer and interval in the timer's sheet. */
    private fun setTimer(delay: Int, every: Int) {
        rule.onNodeWithTag("timer").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("timer-delay-$delay"), timeoutMillis = 5_000)
        rule.onNodeWithTag("timer-delay-$delay").performClick()
        rule.onNodeWithTag("timer-every-$every").performClick()
        rule.onNodeWithTag("timer-every-$every").assertIsSelected()
        // Back, not the scrim: the sheet covers the scrim's middle.
        UiDevice.getInstance(InstrumentationRegistry.getInstrumentation()).pressBack()
        rule.waitUntilDoesNotExist(hasTestTag("timer-delay-$delay"), timeoutMillis = 5_000)
    }

    /**
     * Interval shooting over Bluetooth goes on when the screen is left (the
     * notification offers Stop), and a tap on the shutter ends it.
     */
    @Test
    fun intervalOverBluetooth() {
        val timer = (rule.activity.application as XtApplication).cameras.timer
        pairSimulated()
        rule.onNodeWithTag("open-shutter").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("Connected · aim the camera and press"), timeoutMillis = 30_000)
        setTimer(delay = 2, every = 2)
        rule.onNodeWithTag("bt-shutter").performClick()
        rule.waitUntilExactlyOneExists(hasContentDescription("Stop the timer"), timeoutMillis = 5_000)
        rule.waitUntil(15_000) { timer.run.value!!.taken >= 1 }

        rule.onNodeWithContentDescription("Back").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("open-shutter"), timeoutMillis = 5_000)
        val before = timer.run.value!!.taken
        rule.waitUntil(15_000) { timer.run.value!!.taken >= before + 2 }
        val cameras = (rule.activity.application as XtApplication).cameras
        assert(cameras.link.value?.timer == true) { "${cameras.link.value}" }

        rule.onNodeWithTag("open-shutter").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasContentDescription("Stop the timer"), timeoutMillis = 5_000)
        rule.onNodeWithTag("bt-shutter").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("shutter-note") and hasText("Timer ended", substring = true), timeoutMillis = 5_000)
        assertEquals(0, timer.run.value!!.missed)
        assert(!timer.run.value!!.running)
        rule.onNodeWithContentDescription("Back").performClick()
        // The link lets go so Wi-Fi can connect.
        openGallery()
    }

    /** The self-timer on Remote takes one photo; an interval ends when Remote is left. */
    @Test
    fun timerOnRemote() {
        val timer = (rule.activity.application as XtApplication).cameras.timer
        pairSimulated()
        tab("Remote")
        rule.waitUntilExactlyOneExists(hasText("PROVIA", substring = true), timeoutMillis = 15_000)
        setTimer(delay = 2, every = 0)
        rule.onNodeWithTag("shutter").performClick()
        rule.waitUntilExactlyOneExists(hasTestTag("timer-status") and hasText("Photo in", substring = true), timeoutMillis = 5_000)
        rule.waitUntilExactlyOneExists(hasText("Photo saved on the card"), timeoutMillis = 15_000)
        rule.waitUntil(5_000) { !timer.run.value!!.running }
        rule.waitUntilExactlyOneExists(hasText("1375 left"), timeoutMillis = 5_000)

        setTimer(delay = 0, every = 5)
        rule.onNodeWithTag("shutter").performClick()
        rule.waitUntil(30_000) { timer.run.value!!.taken >= 2 }
        rule.onNodeWithContentDescription("Back").performClick()
        rule.waitUntil(5_000) { !timer.run.value!!.running }
        rule.waitUntilExactlyOneExists(hasText("Disconnect"), timeoutMillis = 10_000)
    }

    /** What a thumb taps is at least 48 dp, measured on the element itself (not what's in view). */
    @Test
    fun touchTargets() {
        fun big(tag: String) {
            val node = rule.onNodeWithTag(tag)
            runCatching { node.performScrollTo() } // in a scrolling column: bring it into view
            val b = node.fetchSemanticsNode().touchBoundsInRoot
            with(rule.density) {
                val (w, h) = b.width.toDp() to b.height.toDp()
                assert(w >= 48.dp && h >= 48.dp) { "$tag is $w × $h" }
            }
        }
        pairSimulated()
        listOf("main-action", "clock-on-connect", "share-location", "open-shutter").forEach(::big)
        tab("Settings")
        listOf("smooth-motion", "settings-clock", "settings-location", "settings-simulator").forEach(::big)
        tab("Home")
        rule.onNodeWithTag("open-shutter").performScrollTo().performClick()
        rule.waitUntilExactlyOneExists(hasText("Connected · aim the camera and press"), timeoutMillis = 30_000)
        listOf("bt-shutter", "bt-focus", "timer").forEach(::big)
    }

    /** Sideways, the bar becomes a rail, the viewer puts its details beside the photo, and Remote keeps the live view whole. */
    @Test
    fun landscape() {
        pairSimulated()
        rule.runOnUiThread { rule.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE }
        try {
            rule.waitUntil(10_000) {
                rule.onAllNodes(hasTestTag("nav-bar")).fetchSemanticsNodes().singleOrNull()
                    ?.let { it.boundsInRoot.height > it.boundsInRoot.width } == true
            }
            val root = rule.onRoot().fetchSemanticsNode().boundsInRoot

            openGallery()
            rule.onNodeWithTag("thumb-1").performClick()
            rule.waitUntilExactlyOneExists(hasText("DSCF0048.JPG"), timeoutMillis = 10_000)
            val save = rule.onNodeWithText("Save to phone").fetchSemanticsNode().boundsInRoot
            assert(save.left > root.width / 2) { "the details should sit to the right of the photo: $save" }
            rule.onNodeWithContentDescription("Back").performClick()

            tab("Remote")
            rule.waitUntil(20_000) {
                rule.onAllNodes(hasContentDescription("Take a photo") and isEnabled()).fetchSemanticsNodes().isNotEmpty()
            }
            val live = rule.onNodeWithTag("live-view").fetchSemanticsNode().boundsInRoot
            val shutter = rule.onNodeWithContentDescription("Take a photo").fetchSemanticsNode().boundsInRoot
            assert(shutter.left >= live.right) { "the shutter should stand right of the live view: $shutter vs $live" }
            assert(live.bottom <= root.bottom) { "the live view should fit the height: $live" }
        } finally {
            rule.runOnUiThread { rule.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED }
        }
    }
}

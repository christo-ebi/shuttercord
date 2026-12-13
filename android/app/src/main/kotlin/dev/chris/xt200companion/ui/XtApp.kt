package dev.chris.xt200companion.ui

import androidx.compose.runtime.mutableIntStateOf
import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.ExperimentalSharedTransitionApi
import androidx.compose.animation.SharedTransitionLayout
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.unit.Dp
import dev.chris.xt200companion.ui.components.RailClearance
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.Surface
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Home
import androidx.compose.material.icons.outlined.PhotoLibrary
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.Videocam
import androidx.compose.material.icons.rounded.Home
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Videocam
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.ui.NavDisplay
import dev.chris.xt200companion.data.AppSettings
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ConnectionState
import dev.chris.xt200companion.data.Diagnostics
import dev.chris.xt200companion.data.ImportState
import dev.chris.xt200companion.link.BLUETOOTH_PERMISSIONS
import dev.chris.xt200companion.link.LOCATION_PERMISSIONS
import dev.chris.xt200companion.link.hasBluetoothPermissions
import dev.chris.xt200companion.link.hasLocationPermission
import dev.chris.xt200companion.ui.components.FloatingNavBar
import dev.chris.xt200companion.ui.components.LocalSharedTransitionScope
import dev.chris.xt200companion.ui.components.NavItem
import dev.chris.xt200companion.ui.gallery.GalleryScreen
import dev.chris.xt200companion.ui.home.ClockState
import dev.chris.xt200companion.ui.home.HomeActions
import dev.chris.xt200companion.ui.home.HomeScreen
import dev.chris.xt200companion.ui.home.LocationState
import dev.chris.xt200companion.ui.importing.ImportScreen
import dev.chris.xt200companion.ui.pairing.PairingScreen
import dev.chris.xt200companion.ui.remote.RemoteScreen
import dev.chris.xt200companion.ui.settings.SettingsScreen
import dev.chris.xt200companion.ui.viewer.ViewerScreen
import kotlinx.serialization.Serializable

@Serializable data object Home : NavKey
@Serializable data object Gallery : NavKey
@Serializable data object Remote : NavKey
@Serializable data object SettingsTab : NavKey
@Serializable data object Pairing : NavKey
@Serializable data class Viewer(val handle: Int) : NavKey
@Serializable data object Import : NavKey
@Serializable data object Shutter : NavKey

/** The floating bar's destinations, in order. */
private val tabs = listOf<NavKey>(Home, Gallery, Remote, SettingsTab)
private val tabItems = listOf(
    NavItem("Home", Icons.Outlined.Home, Icons.Rounded.Home),
    NavItem("Gallery", Icons.Outlined.PhotoLibrary, Icons.Rounded.PhotoLibrary),
    NavItem("Remote", Icons.Outlined.Videocam, Icons.Rounded.Videocam),
    NavItem("Settings", Icons.Outlined.Settings, Icons.Rounded.Settings),
)

@OptIn(ExperimentalSharedTransitionApi::class)
@Composable
fun XtApp(cameras: CameraRepository, settings: AppSettings) {
    val backStack = rememberNavBackStack(Home)
    val state by cameras.state.collectAsStateWithLifecycle()
    val saved by cameras.saved.collectAsStateWithLifecycle()
    val simulated by cameras.simulated.collectAsStateWithLifecycle()
    val pairing by cameras.pairing.collectAsStateWithLifecycle()
    val importing by cameras.import.collectAsStateWithLifecycle()
    val clockSetAt by cameras.clockSetAt.collectAsStateWithLifecycle()
    val syncingClock by cameras.syncingClock.collectAsStateWithLifecycle()
    val clockOnConnect by cameras.clockOnConnect.collectAsStateWithLifecycle()
    val shareOn by cameras.shareLocationOn.collectAsStateWithLifecycle()
    val share by cameras.locationShare.collectAsStateWithLifecycle()
    val locationSentAt by cameras.locationSentAt.collectAsStateWithLifecycle()
    val usbCamera by cameras.usb.camera.collectAsStateWithLifecycle()

    // Permissions are asked right before the first action that needs them, in one
    // dialog: "Nearby devices" (the real camera needs it; the simulator doesn't) and
    // notifications (the ongoing connection notice; optional, asked once).
    val context = LocalContext.current
    fun granted(p: String) = ContextCompat.checkSelfPermission(context, p) == PackageManager.PERMISSION_GRANTED
    var afterPermissions by remember { mutableStateOf<(() -> Unit)?>(null) }
    var askedNotifications by rememberSaveable { mutableStateOf(false) }
    val permissions = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        val action = afterPermissions
        afterPermissions = null
        if (cameras.simulated.value || context.hasBluetoothPermissions()) {
            action?.invoke()
        } else {
            cameras.say("Allow Nearby devices so the app can find and talk to your camera.")
        }
    }
    fun withPermissions(action: () -> Unit) {
        val nearby = if (cameras.simulated.value) emptyList() else BLUETOOTH_PERMISSIONS.filterNot(::granted)
        val notify = listOf(Manifest.permission.POST_NOTIFICATIONS).filterNot { askedNotifications || granted(it) }
        if (nearby.isEmpty() && notify.isEmpty()) {
            action()
            return
        }
        askedNotifications = true
        afterPermissions = action
        permissions.launch((nearby + notify).toTypedArray())
    }

    // Location sharing asks for location (and notifications, for the ongoing notice).
    val locationPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        cameras.refreshPermissions()
        if (!context.hasLocationPermission()) cameras.say("Allow location access so the camera can tag your photos.")
    }
    fun allowLocation() {
        askedNotifications = true
        val notify = listOf(Manifest.permission.POST_NOTIFICATIONS).filterNot(::granted)
        val nearby = if (cameras.simulated.value) emptyList() else BLUETOOTH_PERMISSIONS.filterNot(::granted)
        locationPermission.launch((LOCATION_PERMISSIONS.toList() + nearby + notify).toTypedArray())
    }
    // Permissions, the location setting and the USB port can change while we're away.
    LifecycleResumeEffect(Unit) {
        cameras.refreshPermissions()
        cameras.usb.refresh()
        cameras.wifiAccess.refresh()
        onPauseOrDispose {}
    }

    // Linking the camera's access point (Android's companion-device dialog) so later
    // connections skip the "Connect to device" dialog. Declining changes nothing.
    val linkDialog = rememberLauncherForActivityResult(ActivityResultContracts.StartIntentSenderForResult()) {
        if (it.resultCode != Activity.RESULT_OK) Diagnostics.info("wifi", "link dialog closed without linking")
        cameras.wifiAccess.refresh()
    }
    fun linkWifi() {
        val ssid = cameras.saved.value?.wifiSsid ?: return
        cameras.wifiAccess.link(ssid) { sender ->
            runCatching { linkDialog.launch(IntentSenderRequest.Builder(sender).build()) }
                .onFailure { Diagnostics.warn("wifi", "couldn't show the link dialog: ${it.message}") }
        }
    }
    var offerLink by rememberSaveable { mutableStateOf(false) }

    /** What to open once the connection started from Home is up: "gallery" or "import". */
    var afterConnect by rememberSaveable { mutableStateOf<String?>(null) }

    val currentTab = backStack.lastOrNull { it in tabs } ?: Home

    /** Counts taps on Gallery while it's already showing (scrolls it to the top). */
    var galleryReselected by remember { mutableIntStateOf(0) }

    /** Show a top-level destination: the stack becomes Home (+ that tab). */
    fun selectTab(tab: NavKey) {
        if (tab == Gallery && backStack.lastOrNull() == Gallery) galleryReselected++
        if (currentTab == Remote && tab != Remote) cameras.leaveRemote()
        if (tab == Remote) {
            withPermissions {
                backStack.retainAll { it == Home }
                backStack.add(Remote)
            }
            return
        }
        backStack.retainAll { it == Home }
        if (tab != Home) backStack.add(tab)
    }

    fun startImport(handles: List<Int>? = null) {
        if (importing !is ImportState.Running) {
            cameras.clearImport()
            cameras.startImport(handles)
        } else if (handles != null) {
            cameras.say("An import is already running; try again when it's done.")
            return
        }
        if (backStack.last() != Import) backStack.add(Import)
    }

    fun connectThen(next: String?) = withPermissions {
        afterConnect = next
        cameras.connect()
    }

    LaunchedEffect(state) {
        when (state) {
            is ConnectionState.Connected -> {
                val ssid = saved?.wifiSsid
                if (!(state as ConnectionState.Connected).usb && !simulated && ssid != null && cameras.wifiAccess.shouldOffer(ssid)) {
                    cameras.wifiAccess.offered(ssid)
                    offerLink = true
                }
                val next = afterConnect
                afterConnect = null
                when (next) {
                    "gallery" -> if (backStack.last() != Gallery) selectTab(Gallery)
                    "import" -> startImport()
                }
            }
            is ConnectionState.Connecting -> {}
            else -> {
                afterConnect = null
                backStack.removeAll { it is Viewer }
            }
        }
    }

    fun pop() {
        if (backStack.size <= 1) return
        when (backStack.removeAt(backStack.lastIndex)) {
            Remote -> cameras.leaveRemote()
            Pairing -> cameras.resetPairing()
            Import -> cameras.clearImport()
            else -> {}
        }
    }

    // One-off messages from anywhere in the app.
    val snackbar = remember { SnackbarHostState() }
    LaunchedEffect(Unit) { cameras.messages.collect { snackbar.showSnackbar(it) } }

    // The bar slides away while content scrolls down, and comes back on the way up.
    var barShown by remember { mutableStateOf(true) }
    val hideOnScroll = remember {
        object : NestedScrollConnection {
            override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
                if (available.y < -6f) barShown = false else if (available.y > 6f) barShown = true
                return Offset.Zero
            }
        }
    }
    val top = backStack.lastOrNull()
    val barVisible = top in tabs && top != Remote

    val homeActions = HomeActions(
        onPair = {
            cameras.useSimulator(false)
            withPermissions { backStack.add(Pairing) }
        },
        onExploreSimulated = {
            cameras.useSimulator(true)
            if (cameras.saved.value == null) backStack.add(Pairing)
        },
        onConnect = { connectThen(null) },
        onConnectUsb = {
            afterConnect = "gallery"
            cameras.connectUsb()
        },
        onGallery = {
            if (state is ConnectionState.Connected) selectTab(Gallery) else connectThen("gallery")
        },
        onRemote = { selectTab(Remote) },
        onShutter = { withPermissions { if (backStack.last() != Shutter) backStack.add(Shutter) } },
        onImport = {
            if (state is ConnectionState.Connected || importing is ImportState.Running) startImport() else connectThen("import")
        },
        onDisconnect = { cameras.disconnect() },
        onSyncClock = { withPermissions { cameras.syncClock() } },
        onClockOnConnect = { cameras.setClockOnConnect(it) },
        onShareLocation = { on ->
            cameras.setShareLocation(on)
            if (on && !context.hasLocationPermission()) allowLocation()
        },
        onAllowLocation = { allowLocation() },
        onLocationSettings = { context.startActivity(Intent(Settings.ACTION_LOCATION_SOURCE_SETTINGS)) },
        onOpenPhoto = { backStack.add(Viewer(it)) },
    )

    // The surface sets the default text colour (onBackground) for every screen.
    Surface(
        color = MaterialTheme.colorScheme.background,
        // Test tags double as view IDs, so UiAutomator (baseline profiles) can find them.
        modifier = Modifier.fillMaxSize().semantics { testTagsAsResourceId = true },
    ) {
    BoxWithConstraints(Modifier.fillMaxSize().nestedScroll(hideOnScroll)) {
        // Landscape and wide screens: the bar becomes a rail at the start edge, which
        // costs no height and stays put while content scrolls.
        val side = maxWidth > maxHeight && maxWidth >= 600.dp
        SharedTransitionLayout {
            CompositionLocalProvider(LocalSharedTransitionScope provides this, LocalNavSide provides side) {
                NavDisplay(
                    backStack = backStack,
                    onBack = { pop() },
                    transitionSpec = {
                        (fadeIn(tween(260, delayMillis = 60)) + slideInHorizontally(tween(320)) { it / 12 }) togetherWith
                            fadeOut(tween(160))
                    },
                    popTransitionSpec = {
                        (fadeIn(tween(260, delayMillis = 60)) + slideInHorizontally(tween(320)) { -it / 12 }) togetherWith
                            fadeOut(tween(160))
                    },
                    predictivePopTransitionSpec = {
                        fadeIn(tween(220)) togetherWith (fadeOut(tween(220)) + scaleOut(targetScale = 0.9f) +
                            slideOutHorizontally { it / 10 })
                    },
                    entryProvider = entryProvider {
                        entry<Home> {
                            TabContent { HomeScreen(
                                cameras = cameras,
                                saved = saved,
                                state = state,
                                simulated = simulated,
                                importing = importing,
                                usb = usbCamera,
                                clock = ClockState(clockSetAt, syncingClock, clockOnConnect),
                                location = LocationState(shareOn, share, locationSentAt),
                                actions = homeActions,
                            ) }
                        }
                        entry<Gallery> {
                            TabContent { GalleryScreen(
                                cameras = cameras,
                                state = state,
                                paired = saved != null,
                                usb = usbCamera,
                                onConnect = { connectThen(null) },
                                onConnectUsb = { cameras.connectUsb() },
                                onOpen = { backStack.add(Viewer(it)) },
                                onDownload = { startImport(it) },
                                scrollToTop = galleryReselected,
                            ) }
                        }
                        entry<Remote> {
                            RemoteScreen(cameras = cameras, onBack = { selectTab(Home) })
                        }
                        entry<SettingsTab> {
                            TabContent { SettingsScreen(
                                cameras = cameras,
                                settings = settings,
                                saved = saved,
                                simulated = simulated,
                                clock = ClockState(clockSetAt, syncingClock, clockOnConnect),
                                location = LocationState(shareOn, share, locationSentAt),
                                actions = homeActions,
                                onForget = {
                                    cameras.forget()
                                    selectTab(Home)
                                },
                                onLinkWifi = { linkWifi() },
                                onUseSimulator = { on ->
                                    cameras.useSimulator(on)
                                    selectTab(Home)
                                },
                            ) }
                        }
                        entry<Pairing> {
                            PairingScreen(
                                state = pairing,
                                simulated = simulated,
                                onStart = { cameras.pair() },
                                onRetry = { cameras.pair() },
                                onDone = { pop() },
                                onBack = { pop() },
                            )
                        }
                        entry<Shutter> {
                            dev.chris.xt200companion.ui.shutter.ShutterScreen(cameras = cameras, onBack = { pop() })
                        }
                        entry<Import> {
                            ImportScreen(
                                state = importing,
                                cameras = cameras,
                                onStop = { cameras.stopImport() },
                                onDone = { pop() },
                                onBack = { pop() },
                            )
                        }
                        entry<Viewer> { key ->
                            ViewerScreen(
                                cameras = cameras,
                                state = state,
                                start = key.handle,
                                onDownload = { startImport(it) },
                                onBack = { pop() },
                            )
                        }
                    },
                )
            }
        }
        SnackbarHost(
            snackbar,
            Modifier
                .align(Alignment.BottomCenter)
                .navigationBarsPadding()
                .padding(start = if (side && barVisible) RailClearance else 0.dp)
                .padding(bottom = if (barVisible && barShown && !side) 96.dp else 16.dp),
        )
        if (offerLink) {
            AlertDialog(
                onDismissRequest = { offerLink = false },
                title = { Text("Connect without asking?") },
                text = {
                    Text(
                        "Android asks before the app joins the camera's Wi-Fi. Link the camera to this app once " +
                            "and it stops asking. You can change this in Settings.",
                    )
                },
                confirmButton = {
                    TextButton(onClick = {
                        offerLink = false
                        linkWifi()
                    }) { Text("Link camera") }
                },
                dismissButton = { TextButton(onClick = { offerLink = false }) { Text("Not now") } },
            )
        }
        FloatingNavBar(
            items = tabItems,
            selected = tabs.indexOf(currentTab).coerceAtLeast(0),
            visible = barVisible && (barShown || side),
            side = side,
            onSelect = { i ->
                barShown = true
                selectTab(tabs[i])
            },
        )
    }
    }
}

/** True when the navigation bar is a rail at the start edge (landscape, wide screens). */
val LocalNavSide = staticCompositionLocalOf { false }

/** Bottom padding that keeps content clear of the floating bar (little when it's a rail). */
val NavBarClearance: Dp
    @Composable get() = if (LocalNavSide.current) 24.dp else 112.dp

/** A top-level screen, kept clear of the rail when the bar stands at the side. */
@Composable
private fun TabContent(content: @Composable () -> Unit) {
    val side = LocalNavSide.current
    Box(
        if (side) {
            Modifier
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Start))
                .padding(start = RailClearance)
        } else {
            Modifier
        },
    ) { content() }
}

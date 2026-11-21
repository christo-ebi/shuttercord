package dev.chris.xt200companion.ui

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.provider.Settings
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.ui.NavDisplay
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ConnectionState
import dev.chris.xt200companion.data.ImportState
import dev.chris.xt200companion.link.BLUETOOTH_PERMISSIONS
import dev.chris.xt200companion.link.LOCATION_PERMISSIONS
import dev.chris.xt200companion.link.hasBluetoothPermissions
import dev.chris.xt200companion.link.hasLocationPermission
import dev.chris.xt200companion.ui.home.LocationState
import dev.chris.xt200companion.ui.gallery.GalleryScreen
import dev.chris.xt200companion.ui.home.ClockState
import dev.chris.xt200companion.ui.home.HomeActions
import dev.chris.xt200companion.ui.home.HomeScreen
import dev.chris.xt200companion.ui.importing.ImportScreen
import dev.chris.xt200companion.ui.pairing.PairingScreen
import dev.chris.xt200companion.ui.remote.RemoteScreen
import dev.chris.xt200companion.ui.viewer.ViewerScreen
import kotlinx.serialization.Serializable

@Serializable data object Home : NavKey
@Serializable data object Pairing : NavKey
@Serializable data object Gallery : NavKey
@Serializable data class Viewer(val handle: Int) : NavKey
@Serializable data object Remote : NavKey
@Serializable data object Import : NavKey

/** Screens that show the gallery connection and close when it goes away. */
private fun NavKey.needsGallery() = this is Gallery || this is Viewer

@Composable
fun XtApp(cameras: CameraRepository) {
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
    // Permissions and the location setting can change in Settings while we're away.
    LifecycleResumeEffect(Unit) {
        cameras.refreshPermissions()
        onPauseOrDispose {}
    }

    /** What to open once the connection started from Home is up: "gallery" or "import". */
    var afterConnect by rememberSaveable { mutableStateOf<String?>(null) }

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

    LaunchedEffect(state) {
        when (state) {
            is ConnectionState.Connected -> {
                val next = afterConnect
                afterConnect = null
                if (backStack.last() == Home) {
                    when (next) {
                        "gallery" -> backStack.add(Gallery)
                        "import" -> startImport()
                    }
                }
            }
            is ConnectionState.Connecting -> {}
            else -> {
                afterConnect = null
                backStack.removeAll { it.needsGallery() }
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

    NavDisplay(
        backStack = backStack,
        onBack = { pop() },
        entryProvider = entryProvider {
            entry<Home> {
                HomeScreen(
                    saved = saved,
                    state = state,
                    simulated = simulated,
                    importing = importing,
                    clock = ClockState(clockSetAt, syncingClock, clockOnConnect),
                    location = LocationState(shareOn, share, locationSentAt),
                    messages = cameras.messages,
                    actions = HomeActions(
                        onPair = {
                            cameras.useSimulator(false)
                            withPermissions { backStack.add(Pairing) }
                        },
                        onExploreSimulated = {
                            cameras.useSimulator(true)
                            if (cameras.saved.value == null) backStack.add(Pairing)
                        },
                        onGallery = {
                            if (state is ConnectionState.Connected) {
                                backStack.add(Gallery)
                            } else {
                                withPermissions {
                                    afterConnect = "gallery"
                                    cameras.connect()
                                }
                            }
                        },
                        onRemote = { withPermissions { backStack.add(Remote) } },
                        onImport = {
                            if (state is ConnectionState.Connected || importing is ImportState.Running) {
                                startImport()
                            } else {
                                withPermissions {
                                    afterConnect = "import"
                                    cameras.connect()
                                }
                            }
                        },
                        onDisconnect = { cameras.disconnect() },
                        onSyncClock = { withPermissions { cameras.syncClock() } },
                        onClockOnConnect = { cameras.setClockOnConnect(it) },
                        onShareLocation = { on ->
                            cameras.setShareLocation(on)
                            if (on && !context.hasLocationPermission()) allowLocation()
                        },
                        onAllowLocation = { allowLocation() },
                        onLocationSettings = {
                            context.startActivity(Intent(Settings.ACTION_LOCATION_SOURCE_SETTINGS))
                        },
                        onForget = { cameras.forget() },
                        onLeaveSimulator = { cameras.useSimulator(false) },
                    ),
                )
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
            entry<Gallery> {
                GalleryScreen(
                    cameras = cameras,
                    state = state,
                    onBack = { pop() },
                    onOpen = { backStack.add(Viewer(it)) },
                    onDownload = { startImport(it) },
                )
            }
            entry<Import> {
                ImportScreen(state = importing, onStop = { cameras.stopImport() }, onDone = { pop() }, onBack = { pop() })
            }
            entry<Remote> {
                RemoteScreen(cameras = cameras, onBack = { pop() })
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

package dev.chris.xt200companion.ui

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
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
import dev.chris.xt200companion.ui.gallery.GalleryScreen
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

    // The ongoing "connected / importing" notification needs this; ask the first
    // time the user connects. Without it everything still works, just silently.
    val context = LocalContext.current
    val notifications = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    var askedNotifications by rememberSaveable { mutableStateOf(false) }
    fun askForNotifications() {
        if (askedNotifications) return
        askedNotifications = true
        val granted = ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
        if (!granted) notifications.launch(Manifest.permission.POST_NOTIFICATIONS)
    }

    /** What to open once the connection started from Home is up: "gallery" or "import". */
    var afterConnect by rememberSaveable { mutableStateOf<String?>(null) }

    fun startImport() {
        if (importing !is ImportState.Running) {
            cameras.clearImport()
            cameras.startImport()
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
                    canPairForReal = cameras.canPairForReal,
                    importing = importing,
                    messages = cameras.messages,
                    actions = HomeActions(
                        onPair = {
                            cameras.useSimulator(false)
                            backStack.add(Pairing)
                        },
                        onExploreSimulated = {
                            cameras.useSimulator(true)
                            if (cameras.saved.value == null) backStack.add(Pairing)
                        },
                        onGallery = {
                            askForNotifications()
                            if (state is ConnectionState.Connected) {
                                backStack.add(Gallery)
                            } else {
                                afterConnect = "gallery"
                                cameras.connect()
                            }
                        },
                        onRemote = {
                            askForNotifications()
                            backStack.add(Remote)
                        },
                        onImport = {
                            askForNotifications()
                            if (state is ConnectionState.Connected || importing is ImportState.Running) {
                                startImport()
                            } else {
                                afterConnect = "import"
                                cameras.connect()
                            }
                        },
                        onDisconnect = { cameras.disconnect() },
                        onSyncClock = { cameras.syncClock() },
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
                GalleryScreen(cameras = cameras, state = state, onBack = { pop() }, onOpen = { backStack.add(Viewer(it)) })
            }
            entry<Import> {
                ImportScreen(state = importing, onStop = { cameras.stopImport() }, onDone = { pop() }, onBack = { pop() })
            }
            entry<Remote> {
                RemoteScreen(cameras = cameras, onBack = { pop() })
            }
            entry<Viewer> { key ->
                ViewerScreen(cameras = cameras, state = state, start = key.handle, onBack = { pop() })
            }
        },
    )
}

package dev.chris.xt200companion.ui

import androidx.compose.runtime.Composable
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
import dev.chris.xt200companion.ui.gallery.GalleryScreen
import dev.chris.xt200companion.ui.home.HomeActions
import dev.chris.xt200companion.ui.home.HomeScreen
import dev.chris.xt200companion.ui.pairing.PairingScreen
import dev.chris.xt200companion.ui.remote.RemoteScreen
import dev.chris.xt200companion.ui.viewer.ViewerScreen
import kotlinx.serialization.Serializable

@Serializable data object Home : NavKey
@Serializable data object Pairing : NavKey
@Serializable data object Gallery : NavKey
@Serializable data class Viewer(val handle: Int) : NavKey
@Serializable data object Remote : NavKey

/** Screens that show the gallery connection and close when it goes away. */
private fun NavKey.needsGallery() = this is Gallery || this is Viewer

@Composable
fun XtApp(cameras: CameraRepository) {
    val backStack = rememberNavBackStack(Home)
    val state by cameras.state.collectAsStateWithLifecycle()
    val saved by cameras.saved.collectAsStateWithLifecycle()
    val simulated by cameras.simulated.collectAsStateWithLifecycle()
    val pairing by cameras.pairing.collectAsStateWithLifecycle()

    /** Open the gallery once the connection started from Home is up. */
    var galleryWhenConnected by rememberSaveable { mutableStateOf(false) }

    LaunchedEffect(state) {
        when (state) {
            is ConnectionState.Connected -> if (galleryWhenConnected) {
                galleryWhenConnected = false
                if (backStack.last() == Home) backStack.add(Gallery)
            }
            is ConnectionState.Connecting -> {}
            else -> {
                galleryWhenConnected = false
                backStack.removeAll { it.needsGallery() }
            }
        }
    }

    fun pop() {
        if (backStack.size <= 1) return
        when (backStack.removeAt(backStack.lastIndex)) {
            Remote -> cameras.leaveRemote()
            Pairing -> cameras.resetPairing()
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
                            if (state is ConnectionState.Connected) {
                                backStack.add(Gallery)
                            } else {
                                galleryWhenConnected = true
                                cameras.connect()
                            }
                        },
                        onRemote = { backStack.add(Remote) },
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
            entry<Remote> {
                RemoteScreen(cameras = cameras, onBack = { pop() })
            }
            entry<Viewer> { key ->
                ViewerScreen(cameras = cameras, state = state, start = key.handle, onBack = { pop() })
            }
        },
    )
}

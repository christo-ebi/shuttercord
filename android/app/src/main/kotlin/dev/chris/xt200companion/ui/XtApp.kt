package dev.chris.xt200companion.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.ui.NavDisplay
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ConnectionState
import dev.chris.xt200companion.ui.gallery.GalleryScreen
import dev.chris.xt200companion.ui.home.HomeScreen
import dev.chris.xt200companion.ui.remote.RemoteScreen
import dev.chris.xt200companion.ui.viewer.ViewerScreen
import kotlinx.serialization.Serializable

@Serializable data object Home : NavKey
@Serializable data object Gallery : NavKey
@Serializable data class Viewer(val handle: Int) : NavKey
@Serializable data object Remote : NavKey

@Composable
fun XtApp(cameras: CameraRepository) {
    val backStack = rememberNavBackStack(Home)
    val state by cameras.state.collectAsStateWithLifecycle()

    // Screens that need a camera close when the link goes away.
    LaunchedEffect(state is ConnectionState.Connected) {
        if (state !is ConnectionState.Connected) {
            while (backStack.size > 1) backStack.removeAt(backStack.lastIndex)
        }
    }

    NavDisplay(
        backStack = backStack,
        onBack = { if (backStack.size > 1) backStack.removeAt(backStack.lastIndex) },
        entryProvider = entryProvider {
            entry<Home> {
                HomeScreen(
                    state = state,
                    onSimulated = { cameras.openSimulated() },
                    onDisconnect = { cameras.disconnect() },
                    onGallery = { backStack.add(Gallery) },
                    onRemote = { backStack.add(Remote) },
                )
            }
            entry<Gallery> {
                GalleryScreen(
                    cameras = cameras,
                    state = state,
                    onBack = { backStack.removeAt(backStack.lastIndex) },
                    onOpen = { backStack.add(Viewer(it)) },
                )
            }
            entry<Remote> {
                RemoteScreen(cameras = cameras, onBack = { backStack.removeAt(backStack.lastIndex) })
            }
            entry<Viewer> { key ->
                ViewerScreen(
                    cameras = cameras,
                    state = state,
                    start = key.handle,
                    onBack = { backStack.removeAt(backStack.lastIndex) },
                )
            }
        },
    )
}

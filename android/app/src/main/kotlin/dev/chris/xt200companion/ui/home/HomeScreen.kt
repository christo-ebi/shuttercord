package dev.chris.xt200companion.ui.home

import androidx.compose.ui.unit.IntOffset
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.keyframes
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Bluetooth
import androidx.compose.material.icons.rounded.CameraAlt
import androidx.compose.material.icons.rounded.Circle
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.LinkOff
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.Science
import androidx.compose.material.icons.rounded.Usb
import androidx.compose.material.icons.rounded.Videocam
import androidx.compose.material.icons.rounded.Wifi
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.chris.xt200companion.core.SavedCamera
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ConnectionState
import dev.chris.xt200companion.data.ImportState
import dev.chris.xt200companion.data.modelName
import dev.chris.xt200companion.link.UsbCamera
import dev.chris.xt200companion.ui.LocalNavSide
import dev.chris.xt200companion.ui.NavBarClearance
import dev.chris.xt200companion.ui.components.compactHeight
import dev.chris.xt200companion.ui.components.readableWidth
import dev.chris.xt200companion.ui.components.PhotoBackdrop
import dev.chris.xt200companion.ui.components.ShapeBadge

/** Everything Home (and Settings) can ask for. */
class HomeActions(
    val onPair: () -> Unit,
    val onExploreSimulated: () -> Unit,
    val onConnect: () -> Unit,
    val onConnectUsb: () -> Unit,
    val onGallery: () -> Unit,
    val onRemote: () -> Unit,
    /** The Bluetooth shutter (Remote Release, no Wi-Fi). */
    val onShutter: () -> Unit = {},
    val onImport: () -> Unit,
    val onDisconnect: () -> Unit,
    val onSyncClock: () -> Unit,
    val onClockOnConnect: (Boolean) -> Unit,
    val onShareLocation: (Boolean) -> Unit,
    val onAllowLocation: () -> Unit,
    val onLocationSettings: () -> Unit,
    val onOpenPhoto: (Int) -> Unit,
)

@Composable
fun HomeScreen(
    cameras: CameraRepository,
    saved: SavedCamera?,
    state: ConnectionState,
    simulated: Boolean,
    importing: ImportState,
    usb: UsbCamera,
    clock: ClockState,
    location: LocationState,
    actions: HomeActions,
) {
    val hero by cameras.hero.collectAsStateWithLifecycle()
    val caption by cameras.heroCaption.collectAsStateWithLifecycle()
    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState()),
    ) {
        Hero(hero, caption, saved, state, simulated, usb, actions)
        if (saved == null && state !is ConnectionState.Connected) {
            SetupActions(actions, usb)
        } else {
            Column(
                Modifier.readableWidth(720.dp).padding(horizontal = 16.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                val newCount by cameras.newCount.collectAsStateWithLifecycle()
                Bento(state, importing, newCount, actions)
                AnimatedVisibility(
                    state is ConnectionState.Connected,
                    enter = expandVertically() + fadeIn(),
                    exit = shrinkVertically() + fadeOut(),
                ) {
                    Recent(cameras, (state as? ConnectionState.Connected)?.photoCount ?: 0, actions.onOpenPhoto)
                }
                ClockCard(clock, connected = state is ConnectionState.Connected, busy = state is ConnectionState.Connecting, actions)
                LocationCard(location, actions)
                ShutterCard(connected = state is ConnectionState.Connected, actions)
            }
        }
        Spacer(Modifier.height(NavBarClearance))
    }
}

/** The latest photo as a backdrop, the camera's status, and the main action. */
@Composable
private fun Hero(
    image: ImageBitmap?,
    caption: String?,
    saved: SavedCamera?,
    state: ConnectionState,
    simulated: Boolean,
    usb: UsbCamera,
    actions: HomeActions,
) {
    Box(Modifier.fillMaxWidth()) {
        // No photo yet: a soft wash of the theme's colours instead.
        if (image == null) {
            Box(
                Modifier.matchParentSize().background(
                    Brush.verticalGradient(
                        listOf(MaterialTheme.colorScheme.primaryContainer, MaterialTheme.colorScheme.background),
                    ),
                ),
            )
        } else {
            PhotoBackdrop(image, Modifier.matchParentSize(), alpha = 0.85f)
        }
        // Beside the rail the backdrop would start with a hard edge: fade it in instead.
        if (LocalNavSide.current) {
            Box(
                Modifier.matchParentSize().background(
                    Brush.horizontalGradient(
                        0f to MaterialTheme.colorScheme.background,
                        0.3f to MaterialTheme.colorScheme.background.copy(alpha = 0f),
                    ),
                ),
            )
        }
        Column(
            Modifier
                .readableWidth(720.dp)
                .statusBarsPadding()
                .padding(start = 20.dp, end = 20.dp, top = 8.dp, bottom = 20.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                ShapeBadge(Icons.Rounded.CameraAlt, MaterialShapes.Cookie9Sided, size = 42.dp)
                Text(
                    saved?.let { modelName(it.model) } ?: "Companion",
                    style = MaterialTheme.typography.titleLarge,
                    modifier = Modifier.weight(1f),
                )
            }
            // The photo shows through this gap; short screens keep less of it.
            Spacer(Modifier.height(if (compactHeight()) 24.dp else if (saved == null) 72.dp else 120.dp))
            StatusPill(saved, state, simulated)
            Spacer(Modifier.height(12.dp))
            AnimatedContent(
                targetState = headline(saved, state, caption),
                transitionSpec = { (fadeIn(tween(300)) + scaleIn(initialScale = 0.96f)) togetherWith fadeOut(tween(150)) },
                label = "headline",
            ) { (title, body) ->
                Column {
                    Text(title, style = MaterialTheme.typography.displaySmallEmphasized, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    if (body != null) {
                        Spacer(Modifier.height(6.dp))
                        Text(body, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }
            if (saved != null || state is ConnectionState.Connected) {
                Spacer(Modifier.height(20.dp))
                MainAction(state, usb, simulated, actions)
            }
        }
    }
}

private fun headline(saved: SavedCamera?, state: ConnectionState, caption: String?): Pair<String, String?> = when {
    saved == null && state !is ConnectionState.Connected && state !is ConnectionState.Connecting -> "Your X-T200,\non your phone" to "Browse, import and shoot remotely. Pair once; after that the app connects by itself."
    state is ConnectionState.Connecting && state.awaitingOk -> "Press OK\non the camera" to "The camera asks to allow the connection."
    state is ConnectionState.Connecting -> "Connecting…" to state.step
    state is ConnectionState.Connected -> "${state.photoCount} photos\non the card" to
        (if (state.usb) "Connected by USB" else "Connected over Wi-Fi") + " · firmware ${state.info.firmware}"
    state is ConnectionState.Failed -> "Not connected" to state.message
    caption != null -> "Latest shot" to caption
    else -> "Ready when\nyou are" to "Turn the camera on, then connect."
}

/** "Paired · Bluetooth ready", with a pulsing dot while connecting. */
@Composable
private fun StatusPill(saved: SavedCamera?, state: ConnectionState, simulated: Boolean) {
    val (text, color) = when {
        saved == null -> "No camera paired" to MaterialTheme.colorScheme.outline
        state is ConnectionState.Connecting -> "Connecting" to MaterialTheme.colorScheme.tertiary
        state is ConnectionState.Connected -> (if (state.usb) "Connected · USB" else "Connected · Wi-Fi") to Color(0xFF5BD46A)
        state is ConnectionState.Failed -> "Connection lost" to MaterialTheme.colorScheme.error
        else -> "Paired · ready" to Color(0xFF5BD46A)
    }
    val pulse = rememberInfiniteTransition(label = "pulse")
    val alpha by pulse.animateFloat(
        initialValue = 1f,
        targetValue = if (state is ConnectionState.Connecting) 0.25f else 1f,
        animationSpec = infiniteRepeatable(tween(700, easing = FastOutSlowInEasing), RepeatMode.Reverse),
        label = "dot",
    )
    Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHighest.copy(alpha = 0.8f)) {
        Row(
            Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Icon(Icons.Rounded.Circle, null, tint = color, modifier = Modifier.size(10.dp).graphicsLayer { this.alpha = alpha })
            Text(
                if (simulated) "Simulated · $text" else text,
                style = MaterialTheme.typography.labelLarge,
            )
        }
    }
}

/**
 * Connect → (progress) → Open gallery. The pill keeps its place and morphs: while
 * connecting it carries the loading indicator and turns into Cancel; on failure it
 * shakes.
 */
@Composable
private fun MainAction(state: ConnectionState, usb: UsbCamera, simulated: Boolean, actions: HomeActions) {
    val shake = remember { Animatable(0f) }
    LaunchedEffect(state is ConnectionState.Failed) {
        if (state is ConnectionState.Failed) {
            shake.animateTo(0f, keyframes {
                durationMillis = 420
                -14f at 60
                12f at 130
                -8f at 200
                5f at 270
                0f at 420
            })
        }
    }
    val height = ButtonDefaults.MediumContainerHeight
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(
            Modifier.offset { IntOffset(shake.value.dp.roundToPx(), 0) },
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val connecting = state is ConnectionState.Connecting
            val connected = state is ConnectionState.Connected
            Button(
                onClick = when {
                    connecting -> actions.onDisconnect
                    connected -> actions.onGallery
                    else -> actions.onConnect
                },
                modifier = Modifier.weight(1f).height(height).animateContentSize(spring()).testTag("main-action"),
                contentPadding = ButtonDefaults.contentPaddingFor(height),
                shapes = ButtonDefaults.shapesFor(height),
            ) {
                AnimatedContent(
                    targetState = when {
                        connecting -> 1
                        connected -> 2
                        else -> 0
                    },
                    label = "main",
                ) { phase ->
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        when (phase) {
                            1 -> LoadingIndicator(Modifier.size(28.dp), color = MaterialTheme.colorScheme.onPrimary)
                            2 -> Icon(Icons.Rounded.PhotoLibrary, null)
                            else -> Icon(Icons.Rounded.Wifi, null)
                        }
                        Spacer(Modifier.width(10.dp))
                        Text(
                            when (phase) {
                                1 -> "Cancel"
                                2 -> "Open gallery"
                                else -> "Connect"
                            },
                            style = ButtonDefaults.textStyleFor(height),
                        )
                    }
                }
            }
            val showUsb = (usb !is UsbCamera.None || simulated) && !(state is ConnectionState.Connected && state.usb)
            if (showUsb) {
                FilledTonalIconButton(
                    onClick = actions.onConnectUsb,
                    modifier = Modifier.size(height).testTag("connect-usb"),
                    shapes = IconButtonDefaults.shapes(),
                ) { Icon(Icons.Rounded.Usb, contentDescription = "Connect by USB") }
            }
        }
        if (state is ConnectionState.Connected) {
            OutlinedButton(onClick = actions.onDisconnect, modifier = Modifier.fillMaxWidth()) {
                Icon(Icons.Rounded.LinkOff, contentDescription = null)
                Spacer(Modifier.size(8.dp))
                Text("Disconnect")
            }
        }
        when {
            usb is UsbCamera.CardReader && !(state is ConnectionState.Connected && state.usb) ->
                Hint("Camera on USB — tap the USB button to import over the cable.")
            usb is UsbCamera.Webcam ->
                Hint("Camera on USB in webcam mode. For photos, set USB MODE to USB CARD READER.")
        }
    }
}

@Composable
private fun Hint(text: String) {
    Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** Gallery (large), Remote and Import tiles. */
@Composable
private fun Bento(state: ConnectionState, importing: ImportState, newCount: Int?, actions: HomeActions) {
    val idle = state !is ConnectionState.Connecting
    val count = (state as? ConnectionState.Connected)?.photoCount
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp), modifier = Modifier.height(212.dp)) {
        Card(
            onClick = actions.onGallery,
            enabled = idle,
            shape = RoundedCornerShape(28.dp),
            colors = CardDefaults.cardColors(
                containerColor = MaterialTheme.colorScheme.primaryContainer,
                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
            ),
            modifier = Modifier
                .weight(1f)
                .fillMaxSize()
                .testTag("tile-gallery")
                // Spoken even when the tile is half scrolled off and its words are hidden.
                .semantics { contentDescription = if (count != null) "Gallery, $count photos on the card" else "Browse the camera's card" },
        ) {
            Column(Modifier.fillMaxSize().padding(20.dp), verticalArrangement = Arrangement.SpaceBetween) {
                Icon(Icons.Rounded.PhotoLibrary, null, modifier = Modifier.size(40.dp))
                Column {
                    Text(count?.toString() ?: "Browse", style = MaterialTheme.typography.headlineLargeEmphasized)
                    Text(if (count != null) "Photos on card" else "the camera's card", style = MaterialTheme.typography.bodyLarge)
                }
            }
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            SmallTile("Remote", "Live view", Icons.Rounded.Videocam, MaterialShapes.Cookie9Sided, idle, actions.onRemote, Modifier.weight(1f))
            val importLabel = when (importing) {
                is ImportState.Running -> "Importing"
                else -> "Import new photos"
            }
            val importSub = when (importing) {
                is ImportState.Running -> "${importing.done.coerceAtMost(importing.count)} of ${importing.count}"
                else -> when (newCount) {
                    null -> "Skips what you have"
                    0 -> "All on this phone"
                    1 -> "1 new"
                    else -> "$newCount new"
                }
            }
            SmallTile(
                importLabel, importSub, Icons.Rounded.Download, MaterialShapes.Clover4Leaf,
                idle || importing is ImportState.Running, actions.onImport, Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun SmallTile(
    title: String,
    subtitle: String,
    icon: ImageVector,
    shape: androidx.graphics.shapes.RoundedPolygon,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier,
) {
    Card(
        onClick = onClick,
        enabled = enabled,
        shape = RoundedCornerShape(28.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh),
        modifier = modifier.fillMaxWidth().semantics { contentDescription = "$title, $subtitle" },
    ) {
        Row(
            Modifier.fillMaxSize().padding(horizontal = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            ShapeBadge(icon, shape, size = 42.dp)
            Column {
                Text(title, style = MaterialTheme.typography.titleSmall, maxLines = 2)
                Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
            }
        }
    }
}

/** The newest photos on the card, as a strip. */
@Composable
private fun Recent(cameras: CameraRepository, count: Int, onOpen: (Int) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ShapeBadge(Icons.Rounded.PhotoLibrary, MaterialShapes.Flower, size = 36.dp)
            Text("Recent", style = MaterialTheme.typography.titleLarge)
        }
        LazyRow(horizontalArrangement = Arrangement.spacedBy(10.dp), contentPadding = PaddingValues(end = 8.dp)) {
            items((1..minOf(count, 12)).toList(), key = { it }) { handle ->
                val image by produceState(cameras.cachedThumbnail(handle), handle) {
                    if (value == null) value = cameras.thumbnail(handle)
                }
                Card(
                    onClick = { onOpen(handle) },
                    shape = RoundedCornerShape(22.dp),
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh),
                    modifier = Modifier.size(116.dp),
                ) {
                    image?.let {
                        Image(it, contentDescription = "Recent photo $handle", contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize())
                    }
                }
            }
        }
    }
}

/** No camera yet: pair one, or try the simulator. */
@Composable
private fun SetupActions(actions: HomeActions, usb: UsbCamera) {
    val height = ButtonDefaults.MediumContainerHeight
    Column(
        Modifier.readableWidth(720.dp).padding(horizontal = 20.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Button(
            onClick = actions.onPair,
            modifier = Modifier.fillMaxWidth().height(height),
            contentPadding = ButtonDefaults.contentPaddingFor(height),
        ) {
            Icon(Icons.Rounded.Bluetooth, null)
            Spacer(Modifier.width(ButtonDefaults.iconSpacingFor(height)))
            Text("Pair a camera", style = ButtonDefaults.textStyleFor(height))
        }
        FilledTonalButton(
            onClick = actions.onExploreSimulated,
            modifier = Modifier.fillMaxWidth().height(height),
            contentPadding = ButtonDefaults.contentPaddingFor(height),
        ) {
            Icon(Icons.Rounded.Science, null)
            Spacer(Modifier.width(ButtonDefaults.iconSpacingFor(height)))
            Text("Explore with a simulated camera", style = ButtonDefaults.textStyleFor(height))
        }
        if (usb is UsbCamera.CardReader) {
            FilledTonalButton(
                onClick = actions.onConnectUsb,
                modifier = Modifier.fillMaxWidth().height(height).testTag("connect-usb"),
                contentPadding = ButtonDefaults.contentPaddingFor(height),
            ) {
                Icon(Icons.Rounded.Usb, null)
                Spacer(Modifier.width(ButtonDefaults.iconSpacingFor(height)))
                Text("Import over USB", style = ButtonDefaults.textStyleFor(height))
            }
        }
        Text(
            "No camera at hand? The simulated one behaves like an X-T200, so you can try everything.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 4.dp),
        )
        Spacer(Modifier.aspectRatio(4f))
    }
}

/** "FUJIFILM X-T200 (simulated)" → "X-T200". */
internal fun displayModel(model: String): String = modelName(model)

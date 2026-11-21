package dev.chris.xt200companion.ui.home

import androidx.compose.animation.AnimatedContent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Bluetooth
import androidx.compose.material.icons.rounded.CameraAlt
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.LinkOff
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.Science
import androidx.compose.material.icons.rounded.Videocam
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ContainedLoadingIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.LargeFlexibleTopAppBar
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.chris.xt200companion.data.ConnectionState

@Composable
fun HomeScreen(
    state: ConnectionState,
    onSimulated: () -> Unit,
    onDisconnect: () -> Unit,
    onGallery: () -> Unit,
    onRemote: () -> Unit,
) {
    val scroll = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    Scaffold(
        modifier = Modifier.nestedScroll(scroll.nestedScrollConnection),
        topBar = {
            LargeFlexibleTopAppBar(
                title = { Text("X-T200") },
                subtitle = { Text(subtitle(state)) },
                scrollBehavior = scroll,
            )
        },
    ) { padding ->
        Column(
            Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(padding)
                .padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            CameraCard(state)
            AnimatedContent(
                targetState = state is ConnectionState.Connected,
                label = "actions",
            ) { connected ->
                if (connected) {
                    ConnectedActions(onGallery = onGallery, onRemote = onRemote, onDisconnect = onDisconnect)
                } else {
                    SetupActions(busy = state is ConnectionState.Connecting, onSimulated = onSimulated)
                }
            }
        }
    }
}

private fun subtitle(state: ConnectionState) = when (state) {
    ConnectionState.Idle -> "Not connected"
    is ConnectionState.Connecting -> "Connecting…"
    is ConnectionState.Connected -> if (state.simulated) "Simulated camera" else "Connected"
    is ConnectionState.Failed -> "Connection lost"
}

@Composable
private fun CameraCard(state: ConnectionState) {
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.primaryContainer),
        shape = MaterialTheme.shapes.extraLarge,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            Modifier.padding(20.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            Box(Modifier.size(72.dp), contentAlignment = Alignment.Center) {
                if (state is ConnectionState.Connecting) {
                    ContainedLoadingIndicator(Modifier.size(72.dp))
                } else {
                    Surface(
                        shape = MaterialShapes.Cookie9Sided.toShape(),
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.size(72.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                Icons.Rounded.CameraAlt,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onPrimary,
                                modifier = Modifier.size(32.dp),
                            )
                        }
                    }
                }
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                val (title, body) = when (state) {
                    ConnectionState.Idle ->
                        "No camera connected" to "Pair your X-T200 once; after that the app connects by itself."
                    is ConnectionState.Connecting -> "Connecting" to state.step
                    is ConnectionState.Connected ->
                        displayModel(state.info.model) to "${state.photoCount} photos · firmware ${state.info.firmware}"
                    is ConnectionState.Failed -> "Connection lost" to state.message
                }
                Text(
                    title,
                    style = MaterialTheme.typography.titleLarge,
                    color = MaterialTheme.colorScheme.onPrimaryContainer,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    body,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onPrimaryContainer,
                )
            }
        }
    }
}

@Composable
private fun SetupActions(busy: Boolean, onSimulated: () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Button(
            onClick = {},
            enabled = false,
            modifier = Modifier.fillMaxWidth().height(ButtonDefaults.MediumContainerHeight),
            contentPadding = ButtonDefaults.contentPaddingFor(ButtonDefaults.MediumContainerHeight),
        ) {
            Icon(Icons.Rounded.Bluetooth, contentDescription = null)
            Spacer(Modifier.size(ButtonDefaults.iconSpacingFor(ButtonDefaults.MediumContainerHeight)))
            Text("Pair a camera", style = ButtonDefaults.textStyleFor(ButtonDefaults.MediumContainerHeight))
        }
        FilledTonalButton(
            onClick = onSimulated,
            enabled = !busy,
            modifier = Modifier.fillMaxWidth().height(ButtonDefaults.MediumContainerHeight),
            contentPadding = ButtonDefaults.contentPaddingFor(ButtonDefaults.MediumContainerHeight),
        ) {
            Icon(Icons.Rounded.Science, contentDescription = null)
            Spacer(Modifier.size(ButtonDefaults.iconSpacingFor(ButtonDefaults.MediumContainerHeight)))
            Text(
                "Explore with a simulated camera",
                style = ButtonDefaults.textStyleFor(ButtonDefaults.MediumContainerHeight),
            )
        }
        Text(
            "Pairing arrives with Bluetooth support. The simulated camera behaves like an X-T200 over Wi-Fi.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 4.dp),
        )
    }
}

@Composable
private fun ConnectedActions(onGallery: () -> Unit, onRemote: () -> Unit, onDisconnect: () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            ActionTile("Gallery", Icons.Rounded.PhotoLibrary, enabled = true, onClick = onGallery, Modifier.weight(1f))
            ActionTile("Remote", Icons.Rounded.Videocam, enabled = true, onClick = onRemote, Modifier.weight(1f))
        }
        ActionTile("Import new photos", Icons.Rounded.Download, enabled = false, onClick = {}, Modifier.fillMaxWidth())
        OutlinedButton(onClick = onDisconnect, modifier = Modifier.fillMaxWidth()) {
            Icon(Icons.Rounded.LinkOff, contentDescription = null)
            Spacer(Modifier.size(8.dp))
            Text("Disconnect")
        }
    }
}

@Composable
private fun ActionTile(
    label: String,
    icon: ImageVector,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Card(
        onClick = onClick,
        enabled = enabled,
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer),
        modifier = modifier.height(112.dp),
    ) {
        Column(
            Modifier.fillMaxSize().padding(PaddingValues(16.dp)),
            verticalArrangement = Arrangement.SpaceBetween,
        ) {
            Icon(icon, contentDescription = null, tint = MaterialTheme.colorScheme.onSecondaryContainer)
            Text(
                label,
                style = MaterialTheme.typography.titleMedium,
                color = MaterialTheme.colorScheme.onSecondaryContainer,
            )
        }
    }
}

/** "FUJIFILM X-T200 (simulated)" → "X-T200": the maker is implied, and the subtitle already says simulated. */
internal fun displayModel(model: String): String =
    model.substringBefore('(').trim()
        .removePrefix("FUJIFILM").trim()
        .ifEmpty { model.trim() }

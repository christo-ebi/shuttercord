package dev.chris.xt200companion.ui.home

import android.text.format.DateUtils
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateContentSize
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
import androidx.compose.foundation.selection.toggleable
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Bluetooth
import androidx.compose.material.icons.rounded.LocationOff
import androidx.compose.material.icons.rounded.LocationOn
import androidx.compose.material.icons.rounded.CameraAlt
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.LinkOff
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material.icons.rounded.Science
import androidx.compose.material.icons.rounded.Videocam
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ContainedLoadingIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeFlexibleTopAppBar
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.chris.xt200companion.core.SavedCamera
import dev.chris.xt200companion.data.ConnectionState
import dev.chris.xt200companion.data.ImportState
import dev.chris.xt200companion.data.LocationShare
import dev.chris.xt200companion.data.modelName
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow

/** Everything Home can ask for. */
class HomeActions(
    val onPair: () -> Unit,
    val onExploreSimulated: () -> Unit,
    val onGallery: () -> Unit,
    val onRemote: () -> Unit,
    val onImport: () -> Unit,
    val onDisconnect: () -> Unit,
    val onSyncClock: () -> Unit,
    val onClockOnConnect: (Boolean) -> Unit,
    val onShareLocation: (Boolean) -> Unit,
    val onAllowLocation: () -> Unit,
    val onLocationSettings: () -> Unit,
    val onForget: () -> Unit,
    val onLeaveSimulator: () -> Unit,
)

@Composable
fun HomeScreen(
    saved: SavedCamera?,
    state: ConnectionState,
    simulated: Boolean,
    importing: ImportState,
    clock: ClockState,
    location: LocationState,
    messages: Flow<String>,
    actions: HomeActions,
) {
    val scroll = TopAppBarDefaults.exitUntilCollapsedScrollBehavior()
    val snackbar = remember { SnackbarHostState() }
    var confirmForget by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(messages) { messages.collect { snackbar.showSnackbar(it) } }

    Scaffold(
        modifier = Modifier.nestedScroll(scroll.nestedScrollConnection),
        snackbarHost = { SnackbarHost(snackbar) },
        topBar = {
            LargeFlexibleTopAppBar(
                title = { Text(saved?.let { displayModel(it.model) } ?: "Companion") },
                subtitle = { Text(subtitle(saved, state, simulated)) },
                actions = {
                    HomeMenu(
                        paired = saved != null,
                        simulated = simulated,
                        onForget = { confirmForget = true },
                        onLeaveSimulator = actions.onLeaveSimulator,
                    )
                },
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
            CameraCard(saved, state)
            AnimatedContent(targetState = saved != null, label = "actions") { paired ->
                if (paired) {
                    CameraActions(state, importing, clock, location, actions)
                } else {
                    SetupActions(actions)
                }
            }
        }
    }

    if (confirmForget) {
        AlertDialog(
            onDismissRequest = { confirmForget = false },
            title = { Text("Forget this camera?") },
            text = {
                Text(
                    "This phone stops connecting to it. To use it again, pair it again from the camera's " +
                        "PAIRING REGISTRATION screen.",
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    confirmForget = false
                    actions.onForget()
                }) { Text("Forget") }
            },
            dismissButton = { TextButton(onClick = { confirmForget = false }) { Text("Cancel") } },
        )
    }
}

private fun subtitle(saved: SavedCamera?, state: ConnectionState, simulated: Boolean): String {
    val text = when {
        saved == null -> "No camera paired"
        state is ConnectionState.Connecting -> "Connecting…"
        state is ConnectionState.Connected -> "Connected over Wi-Fi"
        state is ConnectionState.Failed -> "Connection lost"
        else -> "Paired"
    }
    return if (simulated) "Simulated camera · $text" else text
}

@Composable
private fun HomeMenu(
    paired: Boolean,
    simulated: Boolean,
    onForget: () -> Unit,
    onLeaveSimulator: () -> Unit,
) {
    if (!paired && !simulated) return
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { open = true }) {
            Icon(Icons.Rounded.MoreVert, contentDescription = "More")
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            if (paired) {
                DropdownMenuItem(
                    text = { Text("Forget this camera") },
                    onClick = {
                        open = false
                        onForget()
                    },
                )
            }
            if (simulated) {
                DropdownMenuItem(
                    text = { Text("Leave the simulator") },
                    onClick = {
                        open = false
                        onLeaveSimulator()
                    },
                )
            }
        }
    }
}

@Composable
private fun CameraCard(saved: SavedCamera?, state: ConnectionState) {
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.primaryContainer),
        shape = MaterialTheme.shapes.extraLarge,
        modifier = Modifier.fillMaxWidth().animateContentSize(),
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
                val title = saved?.let { displayModel(it.model) } ?: "No camera paired"
                val body = when {
                    saved == null -> "Pair your X-T200 once; after that the app connects by itself."
                    state is ConnectionState.Connecting && state.awaitingOk ->
                        "Press OK on the camera to allow the connection"
                    state is ConnectionState.Connecting -> state.step
                    state is ConnectionState.Connected ->
                        "${state.photoCount} photos · firmware ${state.info.firmware}"
                    state is ConnectionState.Failed -> state.message
                    else -> "Firmware ${saved.firmware} · ${saved.wifiSsid}"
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
                    fontWeight = if (state is ConnectionState.Connecting && state.awaitingOk) FontWeight.Bold else null,
                    color = MaterialTheme.colorScheme.onPrimaryContainer,
                )
            }
        }
    }
}

@Composable
private fun SetupActions(actions: HomeActions) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        BigButton("Pair a camera", Icons.Rounded.Bluetooth, enabled = true, tonal = false, onClick = actions.onPair)
        BigButton(
            "Explore with a simulated camera",
            Icons.Rounded.Science,
            enabled = true,
            tonal = true,
            onClick = actions.onExploreSimulated,
        )
        Text(
            "No camera at hand? The simulated one behaves like an X-T200, so you can try everything.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 4.dp),
        )
    }
}

@Composable
private fun BigButton(label: String, icon: ImageVector, enabled: Boolean, tonal: Boolean, onClick: () -> Unit) {
    val height = ButtonDefaults.MediumContainerHeight
    val modifier = Modifier.fillMaxWidth().height(height)
    val padding = ButtonDefaults.contentPaddingFor(height)
    val content: @Composable () -> Unit = {
        Icon(icon, contentDescription = null)
        Spacer(Modifier.size(ButtonDefaults.iconSpacingFor(height)))
        Text(label, style = ButtonDefaults.textStyleFor(height))
    }
    if (tonal) {
        FilledTonalButton(onClick, modifier, enabled, contentPadding = padding) { content() }
    } else {
        Button(onClick, modifier, enabled, contentPadding = padding) { content() }
    }
}

@Composable
private fun CameraActions(
    state: ConnectionState,
    importing: ImportState,
    clock: ClockState,
    location: LocationState,
    actions: HomeActions,
) {
    val idle = state !is ConnectionState.Connecting
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            ActionTile("Gallery", Icons.Rounded.PhotoLibrary, enabled = idle, onClick = actions.onGallery, Modifier.weight(1f))
            ActionTile("Remote", Icons.Rounded.Videocam, enabled = idle, onClick = actions.onRemote, Modifier.weight(1f))
        }
        val importLabel = when (importing) {
            is ImportState.Running -> "Importing · ${importing.done.coerceAtMost(importing.count)} of ${importing.count}"
            else -> "Import new photos"
        }
        ActionTile(importLabel, Icons.Rounded.Download, enabled = idle || importing is ImportState.Running, onClick = actions.onImport, Modifier.fillMaxWidth())
        ClockCard(clock, connected = state is ConnectionState.Connected, busy = !idle, actions)
        LocationCard(location, actions)
        AnimatedContent(targetState = state is ConnectionState.Idle || state is ConnectionState.Failed, label = "link") { off ->
            if (!off) {
                OutlinedButton(onClick = actions.onDisconnect, modifier = Modifier.fillMaxWidth()) {
                    Icon(Icons.Rounded.LinkOff, contentDescription = null)
                    Spacer(Modifier.size(8.dp))
                    Text(if (state is ConnectionState.Connecting) "Cancel" else "Disconnect")
                }
            }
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

/** The camera's clock as Home shows it. */
data class ClockState(
    /** When this phone last set it (epoch ms). */
    val setAt: Long?,
    val syncing: Boolean,
    /** Set it on every connection. */
    val onConnect: Boolean,
)

@Composable
private fun ClockCard(clock: ClockState, connected: Boolean, busy: Boolean, actions: HomeActions) {
    // Re-read "5 minutes ago" once a minute.
    val now by produceState(System.currentTimeMillis()) {
        while (true) {
            delay(60_000)
            value = System.currentTimeMillis()
        }
    }
    Card(
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                Icon(Icons.Rounded.Schedule, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                Column(Modifier.weight(1f)) {
                    Text("Camera clock", style = MaterialTheme.typography.titleMedium)
                    Text(
                        when {
                            clock.syncing -> "Setting it from this phone…"
                            connected -> "Disconnect to set it now"
                            clock.setAt == null -> "Not set from this phone yet"
                            // `now` ticks once a minute, so it can trail a fresh setAt.
                            maxOf(now, clock.setAt) - clock.setAt < 60_000 -> "Set just now"
                            else -> "Set " + DateUtils.getRelativeTimeSpanString(clock.setAt, maxOf(now, clock.setAt), DateUtils.MINUTE_IN_MILLIS)
                        },
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (clock.syncing) {
                    LoadingIndicator(Modifier.size(40.dp))
                } else {
                    FilledTonalButton(onClick = actions.onSyncClock, enabled = !connected && !busy) { Text("Sync now") }
                }
            }
            SwitchRow("Set it every time the app connects", clock.onConnect, actions.onClockOnConnect, "clock-on-connect")
        }
    }
}

/** A label and a switch; the whole row toggles. */
@Composable
private fun SwitchRow(label: String, checked: Boolean, onChange: (Boolean) -> Unit, tag: String) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .fillMaxWidth()
            .clip(MaterialTheme.shapes.small)
            .toggleable(value = checked, role = Role.Switch, onValueChange = onChange)
            .testTag(tag),
    ) {
        Text(label, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
        Switch(checked = checked, onCheckedChange = null)
    }
}

/** Location sharing as Home shows it. */
data class LocationState(
    val on: Boolean,
    val share: LocationShare,
    /** When a location last went to the camera (epoch ms). */
    val sentAt: Long?,
)

/** "5 minutes ago", or "just now" within the first minute (`now` ticks once a minute). */
private fun ago(at: Long, now: Long): String {
    val n = maxOf(now, at)
    return if (n - at < 60_000) "just now" else DateUtils.getRelativeTimeSpanString(at, n, DateUtils.MINUTE_IN_MILLIS).toString()
}

@Composable
private fun LocationCard(location: LocationState, actions: HomeActions) {
    val now by produceState(System.currentTimeMillis()) {
        while (true) {
            delay(60_000)
            value = System.currentTimeMillis()
        }
    }
    val share = location.share
    val status = when (share) {
        LocationShare.Off -> "Tag new photos with where you took them"
        LocationShare.NeedsPermission -> "Allow location access to share it"
        LocationShare.PhoneLocationOff -> "Location is off on this phone"
        LocationShare.Paused -> "Paused while the camera is busy"
        LocationShare.Connecting -> "Connecting to the camera…"
        is LocationShare.Retrying -> "Camera off or out of reach · trying again"
        is LocationShare.Sharing -> when {
            location.sentAt != null -> "Sharing · sent " + ago(location.sentAt, now)
            !share.haveFix -> "Waiting for this phone's location…"
            else -> "Connected · waiting for the camera to ask"
        }
    }
    Card(
        shape = MaterialTheme.shapes.large,
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
        modifier = Modifier.fillMaxWidth().animateContentSize(),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                Icon(
                    if (share is LocationShare.Sharing) Icons.Rounded.LocationOn else Icons.Rounded.LocationOff,
                    contentDescription = null,
                    tint = if (share is LocationShare.Sharing) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Column(Modifier.weight(1f)) {
                    Text("Location for photos", style = MaterialTheme.typography.titleMedium)
                    Text(
                        status,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.testTag("location-status"),
                    )
                }
                when (share) {
                    LocationShare.Connecting -> LoadingIndicator(Modifier.size(40.dp))
                    LocationShare.NeedsPermission ->
                        FilledTonalButton(onClick = actions.onAllowLocation) { Text("Allow") }
                    LocationShare.PhoneLocationOff ->
                        FilledTonalButton(onClick = actions.onLocationSettings) { Text("Turn on") }
                    else -> {}
                }
            }
            SwitchRow("Share this phone's location with the camera", location.on, actions.onShareLocation, "share-location")
            if (location.on) {
                Text(
                    "Stays connected over Bluetooth while the app runs, and pauses while you use Wi-Fi. " +
                        "If photos don't get a location, check the camera's Bluetooth settings: " +
                        "SMARTPHONE SYNC. SETTING should include LOCATION.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

/** "FUJIFILM X-T200 (simulated)" → "X-T200": the maker is implied, and the subtitle already says simulated. */
internal fun displayModel(model: String): String = modelName(model)

package dev.chris.xt200companion.ui.home

import androidx.compose.material.icons.rounded.PhotoCamera
import android.text.format.DateUtils
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.LocationOff
import androidx.compose.material.icons.rounded.LocationOn
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import dev.chris.xt200companion.data.LocationShare
import dev.chris.xt200companion.ui.components.ShapeBadge
import dev.chris.xt200companion.ui.components.SwitchRow
import kotlinx.coroutines.delay

/** The camera's clock as the app shows it. */
data class ClockState(
    /** When this phone last set it (epoch ms). */
    val setAt: Long?,
    val syncing: Boolean,
    /** Set it on every connection. */
    val onConnect: Boolean,
)

/** Location sharing as the app shows it. */
data class LocationState(
    val on: Boolean,
    val share: LocationShare,
    /** When a location last went to the camera (epoch ms). */
    val sentAt: Long?,
)

/** The time now, re-read once a minute (for "5 minutes ago"). */
@Composable
private fun minuteClock(): Long {
    val now by produceState(System.currentTimeMillis()) {
        while (true) {
            delay(60_000)
            value = System.currentTimeMillis()
        }
    }
    return now
}

/** "5 minutes ago", or "just now" within the first minute (`now` ticks once a minute). */
private fun ago(at: Long, now: Long): String {
    val n = maxOf(now, at)
    return if (n - at < 60_000) "just now" else DateUtils.getRelativeTimeSpanString(at, n, DateUtils.MINUTE_IN_MILLIS).toString()
}

@Composable
private fun StatusCard(content: @Composable () -> Unit) {
    Surface(
        shape = RoundedCornerShape(28.dp),
        color = MaterialTheme.colorScheme.surfaceContainer,
        modifier = Modifier.fillMaxWidth().animateContentSize(),
    ) {
        Column(Modifier.padding(18.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) { content() }
    }
}

@Composable
fun ClockCard(clock: ClockState, connected: Boolean, busy: Boolean, actions: HomeActions) {
    val now = minuteClock()
    StatusCard {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            ShapeBadge(Icons.Rounded.Schedule, MaterialShapes.Cookie9Sided, size = 44.dp)
            Column(Modifier.weight(1f)) {
                Text("Camera clock", style = MaterialTheme.typography.titleMedium)
                Text(
                    when {
                        clock.syncing -> "Setting it from this phone…"
                        connected -> "Disconnect to set it now"
                        clock.setAt == null -> "Not set from this phone yet"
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

@Composable
fun LocationCard(location: LocationState, actions: HomeActions) {
    val now = minuteClock()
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
    val sharing = share is LocationShare.Sharing
    StatusCard {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            ShapeBadge(
                if (sharing) Icons.Rounded.LocationOn else Icons.Rounded.LocationOff,
                MaterialShapes.Clover4Leaf,
                size = 44.dp,
                container = if (sharing) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.primaryContainer,
                content = if (sharing) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onPrimaryContainer,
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
                LocationShare.NeedsPermission -> FilledTonalButton(onClick = actions.onAllowLocation) { Text("Allow") }
                LocationShare.PhoneLocationOff -> FilledTonalButton(onClick = actions.onLocationSettings) { Text("Turn on") }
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

@Composable
fun ShutterCard(connected: Boolean, actions: HomeActions) {
    StatusCard {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            ShapeBadge(Icons.Rounded.PhotoCamera, MaterialShapes.Clover4Leaf, size = 44.dp)
            Column(Modifier.weight(1f)) {
                Text("Bluetooth shutter", style = MaterialTheme.typography.titleMedium)
                Text(
                    if (connected) "Disconnect Wi-Fi to use it" else "Take photos without Wi-Fi or live view",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            FilledTonalButton(
                onClick = actions.onShutter,
                enabled = !connected,
                modifier = Modifier.testTag("open-shutter"),
            ) { Text("Open") }
        }
    }
}

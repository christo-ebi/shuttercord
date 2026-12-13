package dev.chris.xt200companion.ui.viewer

import android.net.Uri
import androidx.annotation.OptIn
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.compose.ContentFrame
import androidx.media3.ui.compose.SURFACE_TYPE_TEXTURE_VIEW
import androidx.media3.ui.compose.state.rememberPlayPauseButtonState
import androidx.media3.ui.compose.state.rememberProgressStateWithTickInterval
import dev.chris.xt200companion.ui.components.clockText

/**
 * Plays a movie saved on the phone, in place of its thumbnail: play and pause, a
 * seek bar with the time, and a button to put the thumbnail back. Pauses when the
 * app goes to the background; the player is released when this leaves the screen.
 */
@OptIn(UnstableApi::class)
@Composable
fun MoviePlayer(
    uri: Uri,
    corner: Dp,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
    startAt: Long = 0,
    onProgress: (Long) -> Unit = {},
) {
    val context = LocalContext.current
    val player = remember(uri) {
        ExoPlayer.Builder(context).build().apply {
            setMediaItem(MediaItem.fromUri(uri), startAt)
            prepare()
            playWhenReady = true
        }
    }
    var failed by remember(player) { mutableStateOf(false) }
    DisposableEffect(player) {
        val listener = object : Player.Listener {
            override fun onPlayerError(error: PlaybackException) {
                failed = true
            }
        }
        player.addListener(listener)
        onDispose {
            player.removeListener(listener)
            player.release()
        }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { player.pause() }
    val playPause = rememberPlayPauseButtonState(player)
    val progress = rememberProgressStateWithTickInterval(player, tickIntervalMs = 250)
    val length = progress.durationMs.takeIf { it != C.TIME_UNSET && it > 0 }
    LaunchedEffect(progress.currentPositionMs) { onProgress(progress.currentPositionMs) }

    // A dark page behind the picture, whatever shape the thumbnail was.
    Box(
        modifier.fillMaxSize().clip(RoundedCornerShape(corner)).background(Color.Black).testTag("movie-player"),
        contentAlignment = Alignment.Center,
    ) {
        ContentFrame(
            player,
            Modifier.clip(RoundedCornerShape(corner)),
            surfaceType = SURFACE_TYPE_TEXTURE_VIEW,
            shutter = {},
        )
        if (failed) {
            Surface(shape = CircleShape, color = MaterialTheme.colorScheme.scrim.copy(alpha = 0.6f), contentColor = Color.White) {
                Text(
                    "This video can't be played on the phone",
                    Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
                    style = MaterialTheme.typography.labelLarge,
                )
            }
        }
        Surface(
            shape = CircleShape,
            color = MaterialTheme.colorScheme.scrim.copy(alpha = 0.6f),
            contentColor = Color.White,
            modifier = Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(12.dp),
        ) {
            Row(Modifier.padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                val white = IconButtonDefaults.iconButtonColors(contentColor = Color.White)
                IconButton(onClick = playPause::onClick, enabled = playPause.isEnabled, colors = white) {
                    Icon(
                        if (playPause.showPlay) Icons.Rounded.PlayArrow else Icons.Rounded.Pause,
                        contentDescription = if (playPause.showPlay) "Play" else "Pause",
                    )
                }
                Text(
                    clockText(progress.currentPositionMs),
                    style = MaterialTheme.typography.labelMedium,
                    modifier = Modifier.testTag("movie-position"),
                )
                Spacer(Modifier.width(8.dp))
                Slider(
                    value = if (length != null) (progress.currentPositionMs.toFloat() / length).coerceIn(0f, 1f) else 0f,
                    onValueChange = { f -> length?.let { player.seekTo((f * it).toLong()) } },
                    enabled = length != null,
                    colors = SliderDefaults.colors(
                        thumbColor = Color.White,
                        activeTrackColor = Color.White,
                        inactiveTrackColor = Color.White.copy(alpha = 0.3f),
                    ),
                    modifier = Modifier.weight(1f).semantics {
                        contentDescription = "Position in the video"
                        stateDescription = "${clockText(progress.currentPositionMs)} of ${length?.let(::clockText) ?: "unknown"}"
                    },
                )
                Spacer(Modifier.width(8.dp))
                Text(length?.let(::clockText) ?: "–:––", style = MaterialTheme.typography.labelMedium)
                IconButton(onClick = onClose, colors = white) { Icon(Icons.Rounded.Close, contentDescription = "Close video") }
            }
        }
    }
}

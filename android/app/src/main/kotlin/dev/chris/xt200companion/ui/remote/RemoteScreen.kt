package dev.chris.xt200companion.ui.remote

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.chris.xt200companion.core.RemoteControl
import dev.chris.xt200companion.core.RemoteEvent
import dev.chris.xt200companion.core.RemoteState
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.LiveSession
import dev.chris.xt200companion.data.LiveStatus

/** The camera's live view frame is 4:3 with the 3:2 picture letterboxed inside it. */
private const val FRAME_ASPECT = 4f / 3f
private const val PICTURE_ASPECT = 3f / 2f

@Composable
fun RemoteScreen(cameras: CameraRepository, onBack: () -> Unit) {
    val session = remember { cameras.startRemote() }
    DisposableEffect(Unit) { onDispose { cameras.stopRemote() } }

    val status by session.status.collectAsStateWithLifecycle()
    val frame by session.frame.collectAsStateWithLifecycle()
    val state by session.state.collectAsStateWithLifecycle()
    val haptics = LocalHapticFeedback.current
    val snackbar = remember { SnackbarHostState() }
    var showSettings by rememberSaveable { mutableStateOf(false) }

    LaunchedEffect(session) {
        session.events.collect { e ->
            when (e) {
                RemoteEvent.Shooting -> haptics.performHapticFeedback(HapticFeedbackType.Confirm)
                RemoteEvent.Shot -> snackbar.showSnackbar("Photo saved on the card")
                is RemoteEvent.Failed -> snackbar.showSnackbar(e.reason)
            }
        }
    }

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        // Live view, centred; taps focus there.
        Box(
            Modifier.align(Alignment.Center).fillMaxWidth().aspectRatio(FRAME_ASPECT).testTag("live-view"),
        ) {
            frame?.let {
                Image(it, contentDescription = "Live view", contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize())
            }
            FocusLayer(state, onTap = { x, y ->
                haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
                session.focusAt(x, y)
            })
        }

        // Starting / ended overlay.
        when (val s = status) {
            is LiveStatus.Starting -> Column(
                Modifier.align(Alignment.Center),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                LoadingIndicator()
                Text(s.step, color = Color.White, style = MaterialTheme.typography.bodyLarge)
            }
            is LiveStatus.Ended -> Text(
                s.reason ?: "Live view ended.",
                color = Color.White,
                textAlign = TextAlign.Center,
                modifier = Modifier.align(Alignment.Center).padding(32.dp),
            )
            LiveStatus.Live -> {}
        }

        // Top: back and the camera's readout.
        Row(
            Modifier.fillMaxWidth().statusBarsPadding().padding(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = onBack) {
                Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back", tint = Color.White)
            }
            Text(
                state?.readout ?: "",
                color = Color.White,
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.weight(1f).testTag("readout"),
            )
            state?.shotsLeft?.let {
                Text("$it", color = Color.White.copy(alpha = 0.7f), style = MaterialTheme.typography.labelLarge)
                Spacer(Modifier.size(12.dp))
            }
        }

        // Bottom: settings and the shutter.
        Row(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().navigationBarsPadding().padding(bottom = 32.dp),
            horizontalArrangement = Arrangement.SpaceEvenly,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            FilledTonalIconButton(
                onClick = { showSettings = true },
                enabled = status == LiveStatus.Live,
                modifier = Modifier.size(56.dp),
            ) { Icon(Icons.Rounded.Tune, contentDescription = "Settings") }
            Shutter(
                enabled = status == LiveStatus.Live && state?.shooting != true,
                busy = state?.shooting == true,
                onClick = { session.shoot() },
            )
            Spacer(Modifier.size(56.dp))
        }

        SnackbarHost(
            snackbar,
            Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = 140.dp),
        ) { Snackbar(it) }
    }

    if (showSettings) {
        ModalBottomSheet(onDismissRequest = { showSettings = false }) {
            Settings(state?.controls.orEmpty(), onSet = { code, value -> session.set(code, value) })
        }
    }
}

/** Big round shutter that squishes into a cookie shape while pressed or shooting. */
@Composable
private fun Shutter(enabled: Boolean, busy: Boolean, onClick: () -> Unit) {
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val scale by animateFloatAsState(if (pressed || busy) 0.88f else 1f, label = "shutter")
    Surface(
        onClick = onClick,
        enabled = enabled,
        shape = if (pressed || busy) MaterialShapes.Cookie9Sided.toShape() else CircleShape,
        color = Color.White,
        interactionSource = interaction,
        modifier = Modifier.size(84.dp).graphicsLayer { scaleX = scale; scaleY = scale }.testTag("shutter"),
    ) {
        Box(contentAlignment = Alignment.Center) {
            if (busy) LoadingIndicator(color = Color.Black)
        }
    }
}

/** Taps → fractions of the picture (not the letterboxed frame); draws the camera's focus box. */
@Composable
private fun FocusLayer(state: RemoteState?, onTap: (Float, Float) -> Unit) {
    val box = state?.focusBox
    val color = if (state?.focused == true) Color(0xFF7BE07B) else Color.White
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val pictureHeight = constraints.maxWidth / PICTURE_ASPECT
        val top = (constraints.maxHeight - pictureHeight) / 2f
        Canvas(
            Modifier.fillMaxSize().pointerInput(Unit) {
                detectTapGestures { p ->
                    val y = (p.y - top) / pictureHeight
                    if (y in 0f..1f) onTap(p.x / size.width, y)
                }
            },
        ) {
            box ?: return@Canvas
            drawRoundRect(
                color = color,
                topLeft = Offset(box.x * size.width, top + box.y * pictureHeight),
                size = Size(box.width * size.width, box.height * pictureHeight),
                cornerRadius = CornerRadius(12f, 12f),
                style = Stroke(width = 3.dp.toPx()),
            )
        }
    }
}

@Composable
private fun Settings(controls: List<RemoteControl>, onSet: (UShort, UInt) -> Unit) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 20.dp).padding(bottom = 32.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        if (controls.isEmpty()) {
            Text("The camera offers no settings in this mode.", style = MaterialTheme.typography.bodyMedium)
        }
        controls.forEach { c ->
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(c.label, style = MaterialTheme.typography.titleSmall)
                Row(
                    Modifier.horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    c.choices.forEach { choice ->
                        FilterChip(
                            selected = choice.value == c.current,
                            onClick = { onSet(c.code, choice.value) },
                            label = { Text(choice.label) },
                        )
                    }
                }
            }
        }
    }
}

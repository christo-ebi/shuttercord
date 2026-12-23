package dev.chris.xt200companion.ui.remote

import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.material3.Button
import androidx.compose.ui.draw.clip

import androidx.compose.material.icons.rounded.CenterFocusStrong

import androidx.compose.foundation.shape.RoundedCornerShape

import androidx.compose.foundation.layout.height

import androidx.compose.animation.core.tween

import androidx.compose.animation.core.spring

import androidx.compose.animation.core.rememberInfiniteTransition

import androidx.compose.animation.core.infiniteRepeatable

import androidx.compose.animation.core.animateFloat

import androidx.compose.animation.core.RepeatMode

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
import dev.chris.xt200companion.data.TimerTarget
import dev.chris.xt200companion.ui.components.TimerButton
import dev.chris.xt200companion.ui.components.statusText

/** The camera's live view frame is 4:3 with the 3:2 picture letterboxed inside it. */
private const val FRAME_ASPECT = 4f / 3f
private const val PICTURE_ASPECT = 3f / 2f

@Composable
fun RemoteScreen(cameras: CameraRepository, onBack: () -> Unit) {
    // Bumped by "Try again": a session that ended is replaced by a new one.
    var attempt by rememberSaveable { mutableIntStateOf(0) }
    val session = remember(attempt) { cameras.startRemote() }

    val status by session.status.collectAsStateWithLifecycle()
    val frame by session.frame.collectAsStateWithLifecycle()
    val state by session.state.collectAsStateWithLifecycle()
    val haptics = LocalHapticFeedback.current
    val snackbar = remember { SnackbarHostState() }
    val plan by cameras.timerPlan.collectAsStateWithLifecycle()
    val lastRun by cameras.timer.run.collectAsStateWithLifecycle()
    val timed = lastRun?.takeIf { it.running && it.target == TimerTarget.Remote }
    var showSettings by rememberSaveable { mutableStateOf(false) }

    LaunchedEffect(session) {
        session.events.collect { e ->
            when (e) {
                RemoteEvent.Shooting -> haptics.performHapticFeedback(HapticFeedbackType.Confirm)
                // Interval shooting counts its photos itself; a message each would pile up.
                RemoteEvent.Shot -> if (cameras.timer.run.value?.let { it.running && it.plan.interval } != true) {
                    snackbar.showSnackbar("Photo saved on the card")
                }
                is RemoteEvent.Failed -> snackbar.showSnackbar(e.reason)
            }
        }
    }

    BoxWithConstraints(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surfaceContainerLowest)) {
        // Landscape: the readout on the left, the live view at full height, the
        // controls in a column on the right, as in a camera app.
        val wide = maxWidth > maxHeight
        val live = status == LiveStatus.Live

        val liveView = @Composable { modifier: Modifier ->
            // Live view; taps focus there. Starting / ended show over it.
            Box(modifier.clip(RoundedCornerShape(20.dp)).background(Color.Black).testTag("live-view")) {
                frame?.let {
                    Image(it, contentDescription = "Live view", contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize())
                }
                FocusLayer(state, onTap = { x, y ->
                    haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
                    session.focusAt(x, y)
                })
                when (val s = status) {
                    is LiveStatus.Starting -> Column(
                        Modifier.align(Alignment.Center),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(16.dp),
                    ) {
                        LoadingIndicator()
                        Text(s.step, color = Color.White, style = MaterialTheme.typography.bodyLarge)
                    }
                    is LiveStatus.Ended -> Column(
                        Modifier.align(Alignment.Center).padding(32.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(20.dp),
                    ) {
                        Text(
                            (s.reason ?: "Live view ended.").replaceFirstChar { it.uppercase() },
                            color = Color.White,
                            textAlign = TextAlign.Center,
                        )
                        Button(onClick = { attempt++ }, modifier = Modifier.testTag("remote-retry")) { Text("Try again") }
                    }
                    LiveStatus.Live -> {}
                }
            }
        }
        val readout = @Composable { modifier: Modifier ->
            Text(
                state?.readout ?: "",
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = if (wide) 6 else 2,
                modifier = modifier.testTag("readout"),
            )
        }
        val timerStatus = @Composable { modifier: Modifier ->
            lastRun.statusText(TimerTarget.Remote)?.let {
                Text(
                    it,
                    style = MaterialTheme.typography.titleMedium,
                    color = MaterialTheme.colorScheme.onSurface,
                    modifier = modifier.testTag("timer-status"),
                )
            }
        }
        val timerButton = @Composable {
            TimerButton(plan, enabled = live && timed == null, onChange = cameras::setTimerPlan)
        }
        val shotsLeft = @Composable {
            state?.shotsLeft?.let {
                Text("$it left", color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.labelLarge)
            }
        }
        val controls = @Composable {
            FilledTonalIconButton(
                onClick = { showSettings = true },
                enabled = live,
                modifier = Modifier.size(64.dp),
            ) { Icon(Icons.Rounded.Tune, contentDescription = "Settings") }
            Shutter(
                enabled = timed != null || live && state?.shooting != true,
                busy = state?.shooting == true,
                countdown = timed?.secondsLeft,
                onClick = {
                    when {
                        timed != null -> cameras.timer.stop()
                        !plan.off -> cameras.startTimer(TimerTarget.Remote)
                        else -> session.shoot()
                    }
                },
            )
            FilledTonalIconButton(
                onClick = { session.focusAt(0.5f, 0.5f) },
                enabled = live,
                modifier = Modifier.size(64.dp),
            ) { Icon(Icons.Rounded.CenterFocusStrong, contentDescription = "Focus in the centre") }
        }

        if (wide) {
            Row(
                Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing).padding(12.dp),
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Column(Modifier.weight(1f).fillMaxHeight(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    FilledTonalIconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                    AnimatedVisibility(live, enter = fadeIn(), exit = fadeOut()) { LivePill(true) }
                    readout(Modifier)
                    shotsLeft()
                    timerButton()
                    timerStatus(Modifier)
                }
                liveView(Modifier.fillMaxHeight().aspectRatio(FRAME_ASPECT, matchHeightConstraintsFirst = true))
                Box(Modifier.weight(1f).fillMaxHeight(), contentAlignment = Alignment.CenterEnd) {
                    Surface(
                        shape = CircleShape,
                        color = MaterialTheme.colorScheme.surfaceContainerHigh,
                        shadowElevation = 8.dp,
                        modifier = Modifier.width(120.dp).fillMaxHeight(),
                    ) {
                        Column(
                            Modifier.padding(vertical = 18.dp),
                            verticalArrangement = Arrangement.SpaceBetween,
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) { controls() }
                    }
                }
            }
            SnackbarHost(
                snackbar,
                Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = 16.dp),
            ) { Snackbar(it) }
        } else {
            liveView(
                Modifier
                    .align(Alignment.Center)
                    .padding(bottom = 96.dp)
                    .fillMaxWidth()
                    .aspectRatio(FRAME_ASPECT),
            )

            // Top: back and the camera's readout.
            Column(Modifier.fillMaxWidth().statusBarsPadding().padding(8.dp)) {
                Row(
                    Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    FilledTonalIconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                    Spacer(Modifier.size(10.dp))
                    AnimatedVisibility(live, enter = fadeIn(), exit = fadeOut()) { LivePill(true) }
                    Spacer(Modifier.weight(1f))
                    shotsLeft()
                    Spacer(Modifier.size(12.dp))
                    timerButton()
                }
                readout(Modifier.padding(start = 8.dp, top = 8.dp, end = 8.dp))
                timerStatus(Modifier.padding(start = 8.dp, top = 8.dp, end = 8.dp))
            }

            // Bottom: a floating toolbar with settings, the shutter and focus.
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                shadowElevation = 8.dp,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .navigationBarsPadding()
                    .padding(horizontal = 20.dp, vertical = 20.dp)
                    .fillMaxWidth()
                    .height(120.dp),
            ) {
                Row(
                    Modifier.padding(horizontal = 18.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) { controls() }
            }

            SnackbarHost(
                snackbar,
                Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(bottom = 150.dp),
            ) { Snackbar(it) }
        }
    }

    if (showSettings) {
        ModalBottomSheet(onDismissRequest = { showSettings = false }) {
            Settings(state?.controls.orEmpty(), onSet = { code, value -> session.set(code, value) })
        }
    }
}

/** "● LIVE", pulsing while the stream runs. */
@Composable
private fun LivePill(live: Boolean) {
    val pulse = rememberInfiniteTransition(label = "live")
    val a by pulse.animateFloat(1f, 0.3f, infiniteRepeatable(tween(800), RepeatMode.Reverse), label = "dot")
    Surface(shape = CircleShape, color = MaterialTheme.colorScheme.errorContainer) {
        Row(Modifier.padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier.size(8.dp).graphicsLayer { alpha = if (live) a else 0.4f }.clip(CircleShape)
                    .background(MaterialTheme.colorScheme.error),
            )
            Spacer(Modifier.size(6.dp))
            Text("LIVE", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onErrorContainer)
        }
    }
}

/**
 * The shutter: a large cookie that squashes into a circle while pressed (haptic
 * tick), and spins back a little after each shot.
 */
@Composable
private fun Shutter(
    enabled: Boolean,
    busy: Boolean,
    /** Seconds to the timer's next photo (0 while it is taken); null when no timer runs: a tap then stops it. */
    countdown: Int?,
    onClick: () -> Unit,
) {
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val haptics = LocalHapticFeedback.current
    LaunchedEffect(pressed) { if (pressed) haptics.performHapticFeedback(HapticFeedbackType.SegmentTick) }
    val scale by animateFloatAsState(if (pressed || busy) 0.85f else 1f, spring(dampingRatio = 0.45f, stiffness = 500f), label = "shutter")
    var shots by remember { mutableIntStateOf(0) }
    LaunchedEffect(busy) { if (!busy) shots++ }
    val turn by animateFloatAsState(shots * 40f, spring(dampingRatio = 0.6f, stiffness = 120f), label = "turn")
    Surface(
        onClick = onClick,
        enabled = enabled,
        shape = if (pressed || busy) CircleShape else MaterialShapes.Cookie9Sided.toShape(),
        // Greyed out until live view runs, so it doesn't look pressable.
        color = if (enabled || busy) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceContainerHighest,
        interactionSource = interaction,
        modifier = Modifier
            .size(92.dp)
            .graphicsLayer { scaleX = scale; scaleY = scale; rotationZ = turn }
            .semantics { 
                contentDescription = when {
                    countdown != null -> "Stop the timer"
                    busy -> "Taking a photo"
                    else -> "Take a photo"
                }
            }
            .testTag("shutter"),
    ) {
        Box(contentAlignment = Alignment.Center) {
            if (countdown != null && countdown > 0) {
                // The button turns after each shot; the number must stay upright.
                Text("$countdown", style = MaterialTheme.typography.headlineMediumEmphasized, modifier = Modifier.graphicsLayer { rotationZ = -turn })
            } else if (busy) {
                LoadingIndicator(color = MaterialTheme.colorScheme.onPrimary)
            } else {
                Box(Modifier.size(58.dp).clip(CircleShape).background(MaterialTheme.colorScheme.onPrimary.copy(alpha = 0.18f)))
            }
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
                // Opens on the camera's current choice, which may be far along the row.
                val start = c.choices.indexOfFirst { it.value == c.current }.coerceAtLeast(0)
                val row = androidx.compose.foundation.lazy.rememberLazyListState(
                    initialFirstVisibleItemIndex = (start - 1).coerceAtLeast(0),
                )
                androidx.compose.foundation.lazy.LazyRow(
                    state = row,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    modifier = Modifier.testTag("control-${c.code}"),
                ) {
                    items(c.choices.size) { i ->
                        val choice = c.choices[i]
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

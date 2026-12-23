package dev.chris.xt200companion.ui.shutter

import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.CenterFocusStrong
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.toShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.chris.xt200companion.core.ShutterAction
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ConnectionState
import dev.chris.xt200companion.data.TimerTarget
import dev.chris.xt200companion.ui.components.TimerButton
import dev.chris.xt200companion.ui.components.statusText

/**
 * Remote Release over Bluetooth: the camera's shutter button on the phone, with no
 * Wi-Fi and no live view. The shutter fires while held (a burst in a continuous
 * mode) and lets go when released; the focus button half-presses while held.
 * The Bluetooth link stays up while this screen is open.
 */
@Composable
fun ShutterScreen(cameras: CameraRepository, onBack: () -> Unit) {
    DisposableEffect(Unit) {
        cameras.setShutterOpen(true)
        onDispose {
            // Never leave the shutter held down.
            cameras.shutter(ShutterAction.RELEASE)
            cameras.setShutterOpen(false)
        }
    }
    val up by cameras.bluetoothLinkUp.collectAsStateWithLifecycle()
    val problem by cameras.bluetoothLinkProblem.collectAsStateWithLifecycle()
    val state by cameras.state.collectAsStateWithLifecycle()
    val wifi = state is ConnectionState.Connected && !(state as ConnectionState.Connected).usb ||
        state is ConnectionState.Connecting
    val haptics = LocalHapticFeedback.current
    var shots by remember { mutableIntStateOf(0) }
    var note by remember { mutableStateOf<String?>(null) }
    // The shutter is held by hand (not a tap that started or stopped the timer).
    var holding by remember { mutableStateOf(false) }

    val plan by cameras.timerPlan.collectAsStateWithLifecycle()
    val lastRun by cameras.timer.run.collectAsStateWithLifecycle()
    val timed = lastRun?.takeIf { it.running && it.target == TimerTarget.Bluetooth }

    fun send(action: ShutterAction) {
        note = if (cameras.shutter(action)) null else "Not connected yet: nothing was sent."
    }

    val back = @Composable {
        FilledTonalIconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, "Back") }
    }
    val heading = @Composable { align: TextAlign ->
        Text(
            "Bluetooth shutter",
            style = MaterialTheme.typography.displaySmallEmphasized,
            textAlign = align,
        )
        Spacer(Modifier.height(8.dp))
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            if (!up && !wifi) LoadingIndicator(Modifier.size(28.dp))
            Text(
                when {
                    wifi -> "Paused while the camera is connected over Wi-Fi"
                    up -> "Connected · aim the camera and press"
                    problem != null -> "Camera off or asleep? Half-press its shutter · trying again"
                    else -> "Connecting to the camera…"
                },
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = align,
                modifier = Modifier.testTag("shutter-status"),
            )
        }
    }
    val shutter = @Composable {
        HoldButton(
            size = 200.dp,
            // A running timer can be stopped even while the link is down.
            enabled = up || timed != null,
            label = if (timed != null) "Stop the timer" else "Shutter",
            text = when {
                timed == null -> "Shutter"
                timed.secondsLeft > 0 -> "${timed.secondsLeft}"
                else -> "…"
            },
            hint = if (timed != null) "Tap to stop" else null,
            tag = "bt-shutter",
            onDown = {
                haptics.performHapticFeedback(HapticFeedbackType.Confirm)
                holding = false
                when {
                    timed != null -> cameras.timer.stop()
                    !plan.off -> {
                        note = null
                        cameras.startTimer(TimerTarget.Bluetooth)
                    }
                    else -> {
                        holding = true
                        send(ShutterAction.PRESS)
                    }
                }
            },
            onUp = {
                if (holding) {
                    holding = false
                    send(ShutterAction.RELEASE)
                    if (note == null) shots++
                }
            },
        )
    }
    val noteText = @Composable { modifier: Modifier ->
        Text(
            note ?: lastRun.statusText(TimerTarget.Bluetooth) ?: when (shots) {
                0 -> if (plan.off) "Hold to focus, then press" else "Press to start the timer"
                1 -> "1 press sent"
                else -> "$shots presses sent"
            },
            style = MaterialTheme.typography.bodyMedium,
            color = if (note != null) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = modifier.testTag("shutter-note"),
        )
    }
    val timerButton = @Composable {
        TimerButton(plan, enabled = timed == null, onChange = cameras::setTimerPlan)
    }
    val focus = @Composable {
        HoldButton(
            size = 72.dp,
            enabled = up && timed == null,
            label = "Focus",
            tag = "bt-focus",
            onDown = {
                haptics.performHapticFeedback(HapticFeedbackType.SegmentTick)
                send(ShutterAction.FOCUS)
            },
            onUp = { send(ShutterAction.RELEASE) },
            icon = true,
        )
    }

    BoxWithConstraints(
        Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface).windowInsetsPadding(WindowInsets.safeDrawing),
    ) {
        if (maxWidth > maxHeight) {
            // Landscape: words on the left, the shutter in the middle, focus on the right.
            Row(Modifier.fillMaxSize().padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f).fillMaxHeight()) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        back()
                        timerButton()
                    }
                    Column(Modifier.weight(1f).padding(horizontal = 16.dp), verticalArrangement = Arrangement.Center) {
                        heading(TextAlign.Start)
                        Spacer(Modifier.height(16.dp))
                        noteText(Modifier)
                    }
                }
                shutter()
                Box(Modifier.weight(1f), contentAlignment = Alignment.Center) { focus() }
            }
        } else {
            Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
                Row(Modifier.fillMaxWidth().padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    back()
                    Spacer(Modifier.weight(1f))
                    timerButton()
                }
                Column(Modifier.padding(horizontal = 24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    heading(TextAlign.Center)
                }
                Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) { shutter() }
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 24.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    noteText(Modifier.weight(1f))
                    focus()
                }
            }
        }
    }
}

/** A button that acts on touch down and on release, like a camera's shutter. */
@Composable
private fun HoldButton(
    size: Dp,
    enabled: Boolean,
    label: String,
    tag: String,
    onDown: () -> Unit,
    onUp: () -> Unit,
    icon: Boolean = false,
    text: String = label,
    /** A second, smaller line. */
    hint: String? = null,
) {
    // The gesture outlives recompositions: always call the latest ones.
    val down by rememberUpdatedState(onDown)
    val up by rememberUpdatedState(onUp)
    var held by remember { mutableStateOf(false) }
    val squash by animateFloatAsState(if (held) 0.9f else 1f, label = "squash")
    val colors = MaterialTheme.colorScheme
    Surface(
        color = if (!enabled) colors.surfaceContainerHighest else if (icon) colors.secondaryContainer else colors.primary,
        contentColor = if (!enabled) colors.onSurfaceVariant else if (icon) colors.onSecondaryContainer else colors.onPrimary,
        shape = if (icon) CircleShape else MaterialShapes.Cookie9Sided.toShape(),
        modifier = Modifier
            .size(size)
            .graphicsLayer { scaleX = squash; scaleY = squash }
            .clip(if (icon) CircleShape else MaterialShapes.Cookie9Sided.toShape())
            .testTag(tag)
            .semantics {
                role = Role.Button
                contentDescription = label
                // Accessibility: a tap is a press and release.
                onClick {
                    if (!enabled) return@onClick false
                    down()
                    up()
                    true
                }
            }
            .pointerInput(enabled) {
                if (!enabled) return@pointerInput
                detectTapGestures(onPress = {
                    held = true
                    down()
                    tryAwaitRelease()
                    held = false
                    up()
                })
            },
    ) {
        Box(contentAlignment = Alignment.Center) {
            if (icon) {
                Icon(Icons.Rounded.CenterFocusStrong, null, Modifier.size(32.dp))
            } else {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(
                        text,
                        style = if (hint == null) MaterialTheme.typography.titleLarge else MaterialTheme.typography.displayLargeEmphasized,
                    )
                    hint?.let { Text(it, style = MaterialTheme.typography.labelLarge) }
                }
            }
        }
    }
}

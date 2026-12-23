package dev.chris.xt200companion.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Timer
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.chris.xt200companion.data.TimerPlan
import dev.chris.xt200companion.data.TimerRun
import dev.chris.xt200companion.data.TimerTarget
import dev.chris.xt200companion.data.progressText

private val DELAYS = listOf(0, 2, 5, 10)
private val INTERVALS = listOf(0, 2, 5, 10, 30, 60, 300)
private val COUNTS = listOf(10, 30, 100, 300, 0)

private fun seconds(s: Int) = if (s >= 60 && s % 60 == 0) "${s / 60} min" else "$s s"

/** "10 s", "Every 5 s", "10 s, then every 5 s", or "Timer" when off. */
fun TimerPlan.label(): String = when {
    off -> "Timer"
    !interval -> seconds(delaySec)
    delaySec == 0 -> "Every ${seconds(everySec)}"
    else -> "${seconds(delaySec)}, then every ${seconds(everySec)}"
}

/** [label], short enough to sit beside the shots left. */
private fun TimerPlan.shortLabel() =
    if (interval && delaySec > 0) "${seconds(delaySec)} + ${seconds(everySec)}" else label()

/** The running or last timer in words, or null when it says nothing (of [target]'s only). */
fun TimerRun?.statusText(target: TimerTarget): String? {
    val run = this?.takeIf { it.target == target } ?: return null
    return when {
        !run.running && !run.plan.interval ->
            if (run.taken > 0) null else "The timer ended without a photo"
        !run.running -> "Timer ended · " + run.progressText()
        run.secondsLeft == 0 -> "Taking a photo · " + run.progressText()
        run.plan.interval -> "Next in ${run.secondsLeft} s · " + run.progressText()
        else -> "Photo in ${run.secondsLeft} s"
    }
}

/** Opens the self-timer and interval choices; shows what is set. */
@Composable
fun TimerButton(plan: TimerPlan, enabled: Boolean, onChange: (TimerPlan) -> Unit, modifier: Modifier = Modifier) {
    var open by rememberSaveable { mutableStateOf(false) }
    val content: @Composable () -> Unit = {
        Icon(Icons.Rounded.Timer, null, Modifier.size(20.dp))
        Spacer(Modifier.width(8.dp))
        Text(plan.shortLabel(), maxLines = 1)
    }
    val m = modifier.heightIn(min = 48.dp).testTag("timer")
        .semantics { contentDescription = if (plan.off) "Self-timer and interval, off" else "Self-timer and interval: ${plan.label()}" }
    // Filled when set: the shutter won't fire at once.
    if (plan.off) {
        FilledTonalButton(onClick = { open = true }, enabled = enabled, modifier = m) { content() }
    } else {
        Button(onClick = { open = true }, enabled = enabled, modifier = m) { content() }
    }
    if (open) {
        ModalBottomSheet(
            onDismissRequest = { open = false },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        ) { TimerChoices(plan, onChange) }
    }
}

@Composable
private fun TimerChoices(plan: TimerPlan, onChange: (TimerPlan) -> Unit) {
    Column(
        Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 32.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        Choices("Self-timer") {
            for (d in DELAYS) Choice(if (d == 0) "Off" else seconds(d), plan.delaySec == d, "timer-delay-$d") {
                onChange(plan.copy(delaySec = d))
            }
        }
        Choices("Take a photo every") {
            for (e in INTERVALS) Choice(if (e == 0) "Just one photo" else seconds(e), plan.everySec == e, "timer-every-$e") {
                onChange(plan.copy(everySec = e))
            }
        }
        if (plan.interval) {
            Choices("How many") {
                for (n in COUNTS) Choice(if (n == 0) "Until stopped" else "$n photos", plan.count == n, "timer-count-$n") {
                    onChange(plan.copy(count = n))
                }
            }
        }
        Text(
            if (plan.off) {
                "The shutter fires as soon as you press it."
            } else if (plan.interval) {
                "Press the shutter to start, and again to stop. The camera must stay on: turn off its auto power off for " +
                    "long intervals. If a photo takes longer than the interval, the next one waits its turn."
            } else {
                "Press the shutter to start the countdown, and again to stop it."
            },
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun ColumnScope.Choices(title: String, chips: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(title, style = MaterialTheme.typography.titleMedium)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) { chips() }
    }
}

@Composable
private fun Choice(label: String, selected: Boolean, tag: String, onClick: () -> Unit) = FilterChip(
    selected = selected,
    onClick = onClick,
    label = { Text(label) },
    shape = CircleShape,
    modifier = Modifier.testTag(tag),
)

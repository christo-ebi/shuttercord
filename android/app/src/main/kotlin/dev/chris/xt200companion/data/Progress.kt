package dev.chris.xt200companion.data

import dev.chris.xt200companion.core.ProgressListener
import dev.chris.xt200companion.core.ConnectionState as CoreState

/**
 * Hands the core's progress to the UI. The core calls from its worker threads; the
 * callbacks only write to `StateFlow`s, which is thread-safe. After [close], late
 * calls from a cancelled flow are dropped so they cannot overwrite newer state.
 */
class StepListener(
    private val onStep: (String) -> Unit,
    private val onState: (CoreState) -> Unit = {},
) : ProgressListener {
    @Volatile private var open = true

    override fun onStep(text: String) {
        if (open) onStep.invoke(text)
    }

    override fun onState(state: CoreState) {
        if (open) onState.invoke(state)
    }

    fun close() {
        open = false
    }
}


package dev.chris.xt200companion.data

import dev.chris.xt200companion.core.ImportEvent
import dev.chris.xt200companion.core.ImportFailure
import dev.chris.xt200companion.core.ImportListener
import dev.chris.xt200companion.core.ImportSummary
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update

/** Copying photos from the camera into the phone's gallery. */
sealed interface ImportState {
    data object Idle : ImportState

    data class Running(
        /** Files dealt with so far (copied, skipped or failed). */
        val done: Int,
        val count: Int,
        /** The file being copied (counting from 0), and how far along it is. */
        val index: Int = 0,
        val name: String? = null,
        val fileDone: Long = 0,
        val fileTotal: Long = 0,
        val copied: Int = 0,
        val skipped: Int = 0,
        val failed: Int = 0,
        val stopping: Boolean = false,
    ) : ImportState {
        /**
         * 0..1 over the whole import, counting the current file's bytes. The file
         * before it may still be being saved ([done] doesn't count it yet).
         */
        val progress: Float
            get() {
                if (count <= 0) return 0f
                val file = if (fileTotal > 0) fileDone.toFloat() / fileTotal else 0f
                return (maxOf(done.toFloat(), index + file) / count).coerceIn(0f, 1f)
            }
    }

    data class Done(
        val copied: Int,
        val skipped: Int,
        val failures: List<ImportFailure>,
        val bytes: Long,
        val stopped: Boolean,
        /** The last photo saved (`content://`), to open in a gallery app. */
        val last: String?,
        /** How many of [copied] were movies. */
        val videos: Int = 0,
        /**
         * How many of [copied] were already on the phone, saved before the app was
         * reinstalled (Android hid them, so they were fetched again and left as they were).
         */
        val earlier: Int = 0,
    ) : ImportState {
        constructor(s: ImportSummary) : this(
            copied = s.copied.toInt(),
            skipped = s.skipped.toInt(),
            failures = s.failed,
            bytes = s.bytes.toLong(),
            stopped = s.cancelled,
            last = s.locations.lastOrNull { it.startsWith("content://") },
            videos = s.locations.count(::isVideoLocation),
            // The sink answers with the path, not a new entry, for those.
            earlier = s.locations.count { !it.startsWith("content://") },
        )
    }

    data class Failed(val message: String, val copied: Int) : ImportState
}

/** Whether a saved file (a MediaStore or document `content://` URI, or a path) is a movie. */
fun isVideoLocation(location: String): Boolean =
    "/video/" in location || mimeOf(android.net.Uri.decode(location).substringAfterLast('/')).startsWith("video/")

/** Folds the core's import events into [state]. Called from a core worker thread. */
class ImportTracker(private val state: MutableStateFlow<ImportState>) : ImportListener {
    @Volatile private var open = true

    fun close() {
        open = false
    }

    override fun onEvent(event: ImportEvent) {
        if (!open) return
        state.update { s ->
            if (s !is ImportState.Running) return@update s
            when (event) {
                is ImportEvent.Started -> s.copy(
                    count = event.count.toInt(),
                    index = event.index.toInt(),
                    name = event.name,
                    fileDone = 0,
                    fileTotal = event.size.toLong(),
                )
                is ImportEvent.Bytes -> s.copy(fileDone = event.done.toLong(), fileTotal = event.total.toLong())
                is ImportEvent.Skipped -> s.copy(done = s.done + 1, skipped = s.skipped + 1)
                is ImportEvent.Finished -> s.copy(done = s.done + 1, copied = s.copied + 1)
                is ImportEvent.Failed -> s.copy(done = s.done + 1, failed = s.failed + 1)
                is ImportEvent.Cancelled -> s.copy(fileDone = 0, fileTotal = 0)
            }
        }
    }
}

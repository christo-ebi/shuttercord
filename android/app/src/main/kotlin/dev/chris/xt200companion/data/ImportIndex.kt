package dev.chris.xt200companion.data

import dev.chris.xt200companion.core.ImportSinkFfi
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Which camera files this app has imported (by name, size and capture time), kept
 * in `files/imported.txt` as [ImportHistory.line]s. It lets "Import new photos"
 * skip files the user has since deleted or moved on the phone, and the gallery
 * mark what's new. It does not survive uninstalling the app.
 *
 * Thread-safe: the core's import worker adds to it.
 */
class ImportIndex(private val file: File) {
    private val _history = MutableStateFlow(load())

    /** Every imported file. */
    val history: StateFlow<ImportHistory> = _history.asStateFlow()

    private fun load(): ImportHistory =
        runCatching { ImportHistory.parse(file.readLines()) }.getOrDefault(ImportHistory.EMPTY)

    fun contains(name: String, size: Long, captured: String?) = _history.value.contains(name, size, captured)

    @Synchronized
    fun add(name: String, size: Long, captured: String?) {
        val next = _history.value.plus(name, size, captured)
        if (next === _history.value) return
        _history.value = next
        runCatching { file.appendText(ImportHistory.line(name, size, captured) + "\n") }
    }

    /** Forget everything (Settings). */
    @Synchronized
    fun clear() {
        _history.value = ImportHistory.EMPTY
        runCatching { file.delete() }
    }
}

/**
 * Records imports in [index]. With [skipImported] (importing "everything new"),
 * files the index knows are skipped even if they are no longer on the phone.
 */
class IndexedSink(
    private val inner: ImportSinkFfi,
    private val index: ImportIndex,
    private val skipImported: Boolean,
) : ImportSinkFfi {
    private class Pending(val size: Long, val captured: String?)

    private val pending = ConcurrentHashMap<String, Pending>()
    private fun name(relativePath: String) = relativePath.substringAfterLast('/')

    override fun exists(relativePath: String, size: ULong, captured: String?): Boolean {
        val name = name(relativePath)
        if (skipImported && index.contains(name, size.toLong(), captured)) return true
        return inner.exists(relativePath, size, captured).also {
            if (it) index.add(name, size.toLong(), captured)
        }
    }

    override fun begin(relativePath: String, size: ULong, captured: String?): Int {
        pending[relativePath] = Pending(size.toLong(), captured)
        return inner.begin(relativePath, size, captured)
    }

    override fun commit(relativePath: String): String {
        val location = inner.commit(relativePath)
        pending.remove(relativePath)?.let { p ->
            val name = name(relativePath)
            index.add(name, p.size, p.captured)
            // The core numbers a name already used in the import (`DSCF0001-2.JPG`);
            // the camera still calls the file by its own name.
            cameraName(name)?.let { index.add(it, p.size, p.captured) }
        }
        return location
    }

    private fun cameraName(name: String): String? =
        NUMBERED.matchEntire(name)?.let { it.groupValues[1] + it.groupValues[2] }

    private companion object {
        val NUMBERED = Regex("""(.+)-\d+(\.[^.]*)?""")
    }

    override fun abort(relativePath: String) {
        pending.remove(relativePath)
        inner.abort(relativePath)
    }
}

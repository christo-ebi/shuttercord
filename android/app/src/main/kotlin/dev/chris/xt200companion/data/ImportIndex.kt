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

    /** Add many files at once (undated: each matches its name and size); how many were new. */
    @Synchronized
    fun addAll(files: List<Pair<String, Long>>): Int {
        var next = _history.value
        val lines = StringBuilder()
        for ((name, size) in files) {
            val more = next.plus(name, size, null)
            if (more !== next) lines.append(ImportHistory.line(name, size, null)).append('\n')
            next = more
        }
        if (next === _history.value) return 0
        val added = next.size - _history.value.size
        _history.value = next
        runCatching { file.appendText(lines.toString()) }
        return added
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

    /** [size] is the camera file's, also for a phone-sized copy (`DSCF0001_S.JPG`). */
    override fun exists(relativePath: String, size: ULong, exactSize: Boolean, captured: String?): Boolean {
        val name = name(relativePath)
        if (skipImported && index.contains(name, size.toLong(), captured)) return true
        // A photo imported before at either size isn't new.
        if (skipImported && !exactSize && cameraName(name)?.let { index.contains(it, size.toLong(), captured) } == true) return true
        return inner.exists(relativePath, size, exactSize, captured).also {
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
            // The core numbers a name already used in the import (`DSCF0001-2.JPG`) and
            // marks phone-sized copies (`DSCF0001_S.JPG`); the camera still calls the
            // file by its own name, and the size is the camera file's.
            cameraName(name)?.let { index.add(it, p.size, p.captured) }
        }
        return location
    }

    private fun cameraName(name: String): String? {
        val (stem, numbered, small, ext) = RENAMED.matchEntire(name)?.destructured ?: return null
        return if (numbered.isEmpty() && small.isEmpty()) null else stem + ext
    }

    private companion object {
        val RENAMED = Regex("""(.+?)(-\d+)?(_S)?(\.[^.]*)?""")
    }

    override fun abort(relativePath: String) {
        pending.remove(relativePath)
        inner.abort(relativePath)
    }
}

package dev.chris.xt200companion.data

import dev.chris.xt200companion.core.ImportSinkFfi
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Which camera files this app has imported (by name and size), kept in
 * `files/imported.txt`, one `name<TAB>size` per line. It lets "Import new photos"
 * skip files the user has since deleted or moved on the phone, and the gallery
 * mark what's new. It does not survive uninstalling the app.
 *
 * Thread-safe: the core's import worker adds to it.
 */
class ImportIndex(private val file: File) {
    private val _keys = MutableStateFlow(load())

    /** `name|size` of every imported file. */
    val keys: StateFlow<Set<String>> = _keys.asStateFlow()

    private fun load(): Set<String> = runCatching {
        file.readLines().mapNotNull { line ->
            val (name, size) = line.split('\t').takeIf { it.size == 2 } ?: return@mapNotNull null
            key(name, size.toLongOrNull() ?: return@mapNotNull null)
        }.toSet()
    }.getOrDefault(emptySet())

    fun contains(name: String, size: Long) = key(name, size) in _keys.value

    @Synchronized
    fun add(name: String, size: Long) {
        val k = key(name, size)
        if (k in _keys.value) return
        _keys.value = _keys.value + k
        runCatching { file.appendText("$name\t$size\n") }
    }

    /** Forget everything (Settings). */
    @Synchronized
    fun clear() {
        _keys.value = emptySet()
        runCatching { file.delete() }
    }

    companion object {
        fun key(name: String, size: Long) = "$name|$size"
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
    private val sizes = ConcurrentHashMap<String, Long>()
    private fun name(relativePath: String) = relativePath.substringAfterLast('/')

    override fun exists(relativePath: String, size: ULong): Boolean {
        val name = name(relativePath)
        if (skipImported && index.contains(name, size.toLong())) return true
        return inner.exists(relativePath, size).also { if (it) index.add(name, size.toLong()) }
    }

    override fun begin(relativePath: String, size: ULong): Int {
        sizes[relativePath] = size.toLong()
        return inner.begin(relativePath, size)
    }

    override fun commit(relativePath: String): String {
        val location = inner.commit(relativePath)
        sizes.remove(relativePath)?.let { size ->
            val name = name(relativePath)
            index.add(name, size)
            // The core numbers a name already used in the import (`DSCF0001-2.JPG`);
            // the camera still calls the file by its own name.
            cameraName(name)?.let { index.add(it, size) }
        }
        return location
    }

    private fun cameraName(name: String): String? =
        NUMBERED.matchEntire(name)?.let { it.groupValues[1] + it.groupValues[2] }

    private companion object {
        val NUMBERED = Regex("""(.+)-\d+(\.[^.]*)?""")
    }

    override fun abort(relativePath: String) {
        sizes.remove(relativePath)
        inner.abort(relativePath)
    }
}

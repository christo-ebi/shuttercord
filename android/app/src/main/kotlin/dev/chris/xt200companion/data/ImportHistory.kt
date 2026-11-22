package dev.chris.xt200companion.data

/**
 * What has been imported: for each name and size, the capture times seen. Two
 * photos with one name and size but different times (say from two cards) are
 * different files. A null time matches any photo with that name and size: it is
 * an undated photo, or an entry from before times were kept. An undated photo
 * matches any entry with its name and size.
 *
 * Immutable; [ImportIndex] swaps in a new one on every change.
 */
class ImportHistory private constructor(private val entries: Map<String, Set<String?>>) {
    /** Number of files remembered. */
    val size: Int = entries.values.sumOf { it.size }

    fun isEmpty() = entries.isEmpty()

    /** Was the photo [name] of [size] bytes, taken at [captured] (null if unknown), imported? */
    fun contains(name: String, size: Long, captured: String?): Boolean {
        val times = entries[key(name, size)] ?: return false
        return captured == null || null in times || captured in times
    }

    /** With the photo added; this same history if [contains] already says yes. */
    fun plus(name: String, size: Long, captured: String?): ImportHistory {
        if (contains(name, size, captured)) return this
        val k = key(name, size)
        return ImportHistory(entries + (k to (entries[k].orEmpty() + captured)))
    }

    companion object {
        val EMPTY = ImportHistory(emptyMap())

        private fun key(name: String, size: Long) = "$name|$size"

        /** One file of `files/imported.txt`: `name<TAB>size`, then `<TAB>captured` when known. */
        fun line(name: String, size: Long, captured: String?) =
            if (captured == null) "$name\t$size" else "$name\t$size\t$captured"

        /** Read [line]s back; earlier versions wrote no time. Bad lines are skipped. */
        fun parse(lines: List<String>): ImportHistory = lines.fold(EMPTY) { h, line ->
            val parts = line.split('\t')
            val size = parts.getOrNull(1)?.toLongOrNull()
            if (parts.size !in 2..3 || size == null) h
            else h.plus(parts[0], size, parts.getOrNull(2)?.takeIf { it.isNotEmpty() })
        }
    }
}

package dev.chris.xt200companion.data

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class ImportHistoryTest {
    private val t1 = "2026-10-17T10:00:00"
    private val t2 = "2026-11-02T15:30:12"

    @Test
    fun samePhotoTakenAtAnotherTimeIsNew() {
        val h = ImportHistory.EMPTY.plus("DSCF0001.JPG", 100, t1)
        assertTrue(h.contains("DSCF0001.JPG", 100, t1))
        assertFalse(h.contains("DSCF0001.JPG", 100, t2))
        assertFalse(h.contains("DSCF0001.JPG", 101, t1))
        assertFalse(h.contains("DSCF0002.JPG", 100, t1))
    }

    @Test
    fun undatedPhotosFallBackToNameAndSize() {
        val dated = ImportHistory.EMPTY.plus("DSCF0001.JPG", 100, t1)
        assertTrue(dated.contains("DSCF0001.JPG", 100, null))
        // Already covered: an undated entry would make every time match.
        assertSame(dated, dated.plus("DSCF0001.JPG", 100, null))

        val undated = ImportHistory.EMPTY.plus("DSCF0001.JPG", 100, null)
        assertTrue(undated.contains("DSCF0001.JPG", 100, t2))
        assertTrue(undated.contains("DSCF0001.JPG", 100, null))
    }

    @Test
    fun entriesFromEarlierVersionsMatchAnyTime() {
        val h = ImportHistory.parse(listOf("DSCF0001.JPG\t100", "DSCF0002.JPG\t200\t$t1", "junk", "a\tb"))
        assertEquals(2, h.size)
        assertTrue(h.contains("DSCF0001.JPG", 100, t2))
        assertTrue(h.contains("DSCF0002.JPG", 200, t1))
        assertFalse(h.contains("DSCF0002.JPG", 200, t2))
    }

    @Test
    fun linesReadBackAsWritten() {
        val lines = listOf(
            ImportHistory.line("A.JPG", 1, t1),
            ImportHistory.line("A.JPG", 1, t2),
            ImportHistory.line("B.JPG", 2, null),
        )
        val h = ImportHistory.parse(lines)
        assertEquals(3, h.size)
        assertTrue(h.contains("A.JPG", 1, t2))
        assertFalse(h.contains("A.JPG", 1, "2026-01-01T00:00:00"))
        assertTrue(h.contains("B.JPG", 2, t1))
    }

    @Test
    fun indexPersistsTimesAndKeepsOldFiles() {
        val file = File.createTempFile("imported", ".txt").apply { deleteOnExit() }
        file.writeText("OLD.JPG\t5\n")
        val index = ImportIndex(file)
        index.add("DSCF0001.JPG", 100, t1)
        index.add("DSCF0001.JPG", 100, t1)
        index.add("OLD.JPG", 5, t2)
        assertEquals(listOf("OLD.JPG\t5", "DSCF0001.JPG\t100\t$t1"), file.readLines())

        val again = ImportIndex(file)
        assertTrue(again.contains("DSCF0001.JPG", 100, t1))
        assertFalse(again.contains("DSCF0001.JPG", 100, t2))
        assertTrue(again.contains("OLD.JPG", 5, t1))
        again.clear()
        assertTrue(again.history.value.isEmpty())
    }
}

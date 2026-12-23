package dev.chris.xt200companion.data

import android.content.ContentResolver
import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import dev.chris.xt200companion.core.ImportSinkFfi
import dev.chris.xt200companion.core.PlatformException
import java.util.concurrent.ConcurrentHashMap

/**
 * Imports into a folder the user picked with the system folder picker (a document
 * tree: internal storage, an SD card, a USB drive…), in subfolders by [layout].
 *
 * Each file is written as `<name>.part` and renamed when complete, so a broken
 * transfer never leaves half a photo under its real name; [abort] deletes it.
 * Folder listings are cached for the import (the app is the only writer).
 */
class FolderSink(
    context: Context,
    private val tree: Uri,
    private val layout: FolderLayout = FolderLayout.ByDay,
) : ImportSinkFfi {
    private val resolver: ContentResolver = context.contentResolver
    private val rootId = DocumentsContract.getTreeDocumentId(tree)

    /** Directory path ("" = root, "2026-10-17") → document id. */
    private val dirs = ConcurrentHashMap<String, String>().apply { put("", rootId) }

    /** Directory id → (name → size) of the files in it. */
    private val listings = ConcurrentHashMap<String, ConcurrentHashMap<String, Long>>()

    /** Relative path → the `.part` document being written. */
    private val pending = ConcurrentHashMap<String, Uri>()

    private fun docUri(id: String): Uri = DocumentsContract.buildDocumentUriUsingTree(tree, id)

    private data class Child(val id: String, val name: String, val dir: Boolean, val size: Long)

    private fun children(dirId: String): List<Child> {
        val uri = DocumentsContract.buildChildDocumentsUriUsingTree(tree, dirId)
        val cols = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE)
        return resolver.query(uri, cols, null, null, null)?.use { c ->
            buildList {
                while (c.moveToNext()) {
                    add(Child(c.getString(0), c.getString(1), c.getString(2) == Document.MIME_TYPE_DIR, if (c.isNull(3)) 0 else c.getLong(3)))
                }
            }
        } ?: throw PlatformException.Failed("Can't read the chosen folder; choose it again in Settings.")
    }

    /** A file is finished while the next one is looked up, so both threads use it. */
    private fun listing(dirId: String): ConcurrentHashMap<String, Long> = listings.getOrPut(dirId) {
        ConcurrentHashMap(children(dirId).filterNot { it.dir }.associate { it.name to it.size })
    }

    /** The document id of `path` (e.g. `2026-10-17`), created if [create]. */
    @Synchronized
    private fun dir(path: String, create: Boolean): String? {
        dirs[path]?.let { return it }
        val parentPath = path.substringBeforeLast('/', "")
        val name = path.substringAfterLast('/')
        val parent = dir(parentPath, create) ?: return null
        val found = children(parent).firstOrNull { it.dir && it.name == name }?.id
        val id = found ?: if (create) {
            DocumentsContract.createDocument(resolver, docUri(parent), Document.MIME_TYPE_DIR, name)
                ?.let(DocumentsContract::getDocumentId)
                ?: throw PlatformException.Failed("Can't create the folder $name in the chosen folder.")
        } else {
            return null
        }
        dirs[path] = id
        return id
    }

    override fun exists(relativePath: String, size: ULong, exactSize: Boolean, captured: String?): Boolean = platform {
        val dirId = dir(layout.subfolder(relativePath), create = false) ?: return@platform false
        val found = listing(dirId)[relativePath.substringAfterLast('/')] ?: return@platform false
        !exactSize || found == size.toLong()
    }

    override fun begin(relativePath: String, size: ULong, captured: String?): Int = platform {
        abort(relativePath)
        val name = relativePath.substringAfterLast('/')
        val dirId = dir(layout.subfolder(relativePath), create = true)!!
        val uri = DocumentsContract.createDocument(resolver, docUri(dirId), "application/octet-stream", "$name.part")
            ?: throw PlatformException.Failed("The chosen folder refused $name.")
        try {
            val pfd = resolver.openFileDescriptor(uri, "w")
                ?: throw PlatformException.Failed("Could not open $name for writing.")
            pending[relativePath] = uri
            pfd.detachFd()
        } catch (e: Exception) {
            runCatching { DocumentsContract.deleteDocument(resolver, uri) }
            throw e
        }
    }

    override fun commit(relativePath: String): String = platform {
        val name = relativePath.substringAfterLast('/')
        val uri = pending.remove(relativePath) ?: throw PlatformException.Failed("Lost track of $name.")
        val done = try {
            DocumentsContract.renameDocument(resolver, uri, name)
        } catch (e: Exception) {
            runCatching { DocumentsContract.deleteDocument(resolver, uri) }
            throw e
        } ?: uri
        val dirId = dirs[layout.subfolder(relativePath)]
        if (dirId != null) {
            val size = resolver.query(done, arrayOf(Document.COLUMN_SIZE), null, null, null)
                ?.use { if (it.moveToFirst()) it.getLong(0) else 0L } ?: 0L
            listing(dirId)[name] = size
        }
        done.toString()
    }

    override fun abort(relativePath: String) {
        val uri = pending.remove(relativePath) ?: return
        runCatching { DocumentsContract.deleteDocument(resolver, uri) }
    }
}

/** Sends videos to one sink and everything else to another. */
class RoutingSink(private val photos: ImportSinkFfi, private val videos: ImportSinkFfi) : ImportSinkFfi {
    private fun pick(relativePath: String) = if (mimeOf(relativePath.substringAfterLast('/')).startsWith("video/")) videos else photos
    override fun exists(relativePath: String, size: ULong, exactSize: Boolean, captured: String?) =
        pick(relativePath).exists(relativePath, size, exactSize, captured)
    override fun begin(relativePath: String, size: ULong, captured: String?) =
        pick(relativePath).begin(relativePath, size, captured)
    override fun commit(relativePath: String) = pick(relativePath).commit(relativePath)
    override fun abort(relativePath: String) = pick(relativePath).abort(relativePath)
}

/** A human description of where imports go, e.g. `DCIM/X-T200/2026-11-21` (today as the example day). */
fun SaveTarget.describe(layout: FolderLayout, video: Boolean = false): String {
    val today = java.time.LocalDate.now()
    val sub = when (layout) {
        FolderLayout.ByDay -> "/$today"
        FolderLayout.ByMonth -> "/" + today.toString().take(7)
        FolderLayout.Flat -> ""
    }
    return when (this) {
        is SaveTarget.Media -> (if (video) root.movies else root.pictures) + "/X-T200" + sub
        is SaveTarget.Folder -> label + sub
    }
}

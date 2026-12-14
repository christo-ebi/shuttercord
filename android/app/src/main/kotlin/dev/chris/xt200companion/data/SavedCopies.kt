package dev.chris.xt200companion.data

import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.MediaStore
import androidx.core.net.toUri

/**
 * Finds the copy of a camera file that an import saved on the phone, to play a
 * movie from the phone rather than download it again. Looks where imports go now
 * ([target]), by name and size: a file renamed or edited since is not found.
 */
object SavedCopies {
    /** The saved copy of `name` (`size` bytes, any size if null; taken on `day` like `2026-10-17`), or null. */
    fun find(context: Context, target: SaveTarget, layout: FolderLayout, name: String, size: Long?, day: String?): Uri? =
        runCatching {
            when (target) {
                is SaveTarget.Media -> inMedia(context, target.root, name, size)
                is SaveTarget.Folder -> inFolder(context, target.uri.toUri(), layout, name, size, day)
            }
        }.getOrNull()

    /** Anywhere under `<root>/X-T200/`, whatever the folder layout was then. */
    private fun inMedia(context: Context, root: MediaRoot, name: String, size: Long?): Uri? {
        val video = mimeOf(name).startsWith("video/")
        val collection = if (video) {
            MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        } else {
            MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        }
        val base = if (video) root.movies else root.pictures
        val bySize = if (size != null) "${MediaStore.MediaColumns.SIZE} = ? AND " else ""
        val selection = "${MediaStore.MediaColumns.DISPLAY_NAME} = ? AND $bySize${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ?"
        val args = listOfNotNull(name, size?.toString(), "$base/X-T200/%").toTypedArray()
        return context.contentResolver.query(collection, arrayOf(MediaStore.MediaColumns._ID), selection, args, null)?.use {
            if (it.moveToFirst()) Uri.withAppendedPath(collection, it.getLong(0).toString()) else null
        }
    }

    /** In the chosen folder, in the subfolder the current layout gives the file. */
    private fun inFolder(context: Context, tree: Uri, layout: FolderLayout, name: String, size: Long?, day: String?): Uri? {
        val resolver = context.contentResolver
        fun child(parentId: String, wanted: String, dir: Boolean): Pair<String, Long>? {
            val uri = DocumentsContract.buildChildDocumentsUriUsingTree(tree, parentId)
            val cols = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE)
            return resolver.query(uri, cols, null, null, null)?.use { c ->
                while (c.moveToNext()) {
                    if (c.getString(1) == wanted && (c.getString(2) == Document.MIME_TYPE_DIR) == dir) {
                        return@use c.getString(0) to (if (c.isNull(3)) 0L else c.getLong(3))
                    }
                }
                null
            }
        }
        var dirId = DocumentsContract.getTreeDocumentId(tree)
        val sub = layout.subfolder(if (day != null) "$day/$name" else name)
        for (part in sub.split('/').filter { it.isNotEmpty() }) {
            dirId = child(dirId, part, dir = true)?.first ?: return null
        }
        val (id, found) = child(dirId, name, dir = false) ?: return null
        return if (size == null || found == size) DocumentsContract.buildDocumentUriUsingTree(tree, id) else null
    }
}

/** The name a phone-sized copy is saved under: `DSCF0001.JPG` → `DSCF0001_S.JPG`. */
fun phoneSizedName(name: String): String {
    val dot = name.lastIndexOf('.')
    return if (dot <= 0) name + "_S" else name.substring(0, dot) + "_S" + name.substring(dot)
}

package dev.chris.xt200companion.data

import android.content.ContentResolver
import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Bundle
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import dev.chris.xt200companion.core.ImportSinkFfi
import dev.chris.xt200companion.core.PlatformException
import java.util.concurrent.ConcurrentHashMap

/**
 * Imports land in the phone's shared media, where Photos and every gallery app see
 * them: pictures under `Pictures/X-T200/<date>/` and movies under
 * `Movies/X-T200/<date>/` ([MediaRoot.Pictures]), or both under `DCIM/X-T200/`
 * ([MediaRoot.Camera]). The date folder follows [layout].
 *
 * Each file is written as a pending (invisible) entry and only published once the
 * core has every byte, so a cancelled or broken transfer never leaves half a photo
 * in the gallery. Pending entries left by a killed process are cleared by [sweep].
 *
 * The core calls this from a worker thread; MediaStore calls block briefly.
 */
class MediaStoreSink(
    context: Context,
    private val root: MediaRoot = MediaRoot.Pictures,
    private val layout: FolderLayout = FolderLayout.ByDay,
    private val folder: String = "X-T200",
) : ImportSinkFfi {
    private val resolver: ContentResolver = context.contentResolver
    private val pending = ConcurrentHashMap<String, Uri>()

    private enum class Kind(val collection: Uri) {
        Picture(MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)),
        Movie(MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)),
    }

    private fun Kind.root(): String = if (this == Kind.Movie) root.movies else root.pictures

    private class Target(val kind: Kind, val dir: String, val name: String, val mime: String)

    /** `2026-10-17/DSCF0001.JPG` → where and how MediaStore stores it. */
    private fun target(relativePath: String): Target {
        val name = relativePath.substringAfterLast('/')
        val sub = layout.subfolder(relativePath)
        val mime = mimeOf(name)
        val kind = if (mime.startsWith("video/")) Kind.Movie else Kind.Picture
        val dir = listOf(kind.root(), folder, sub).filter { it.isNotEmpty() }.joinToString("/") + "/"
        return Target(kind, dir, name, mime)
    }

    override fun exists(relativePath: String, size: ULong, exactSize: Boolean, captured: String?): Boolean = platform {
        val t = target(relativePath)
        val byName = "${MediaStore.MediaColumns.RELATIVE_PATH} = ? AND ${MediaStore.MediaColumns.DISPLAY_NAME} = ?"
        // A phone-sized copy counts at any size: only complete files are ever published.
        val (selection, args) = if (exactSize) {
            "$byName AND ${MediaStore.MediaColumns.SIZE} = ?" to arrayOf(t.dir, t.name, size.toString())
        } else {
            byName to arrayOf(t.dir, t.name)
        }
        resolver.query(t.kind.collection, arrayOf(MediaStore.MediaColumns._ID), selection, args, null)
            ?.use { it.count > 0 } ?: false
    }

    override fun begin(relativePath: String, size: ULong, captured: String?): Int = platform {
        abort(relativePath) // a leftover from an earlier attempt at the same file
        val t = target(relativePath)
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, t.name)
            put(MediaStore.MediaColumns.MIME_TYPE, t.mime)
            put(MediaStore.MediaColumns.RELATIVE_PATH, t.dir)
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val uri = resolver.insert(t.kind.collection, values)
            ?: throw PlatformException.Failed("The phone's storage refused ${t.name}.")
        try {
            val pfd = resolver.openFileDescriptor(uri, "w")
                ?: throw PlatformException.Failed("Could not open ${t.name} for writing.")
            pending[relativePath] = uri
            pfd.detachFd() // the core owns and closes it
        } catch (e: Exception) {
            resolver.delete(uri, null, null)
            throw e
        }
    }

    override fun commit(relativePath: String): String = platform {
        val uri = pending.remove(relativePath)
            ?: throw PlatformException.Failed("Lost track of ${relativePath.substringAfterLast('/')}.")
        val values = ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }
        if (resolver.update(uri, values, null, null) != 1) {
            resolver.delete(uri, null, null)
            throw PlatformException.Failed("The phone's storage did not keep ${relativePath.substringAfterLast('/')}.")
        }
        val t = target(relativePath)
        val given = runCatching {
            resolver.query(uri, arrayOf(MediaStore.MediaColumns.DISPLAY_NAME), null, null, null)
                ?.use { if (it.moveToFirst()) it.getString(0) else null }
        }.getOrNull()
        // Renamed "NAME (1)": a file of that name is already there that the app can't
        // see (saved before the app was reinstalled, or by another app), so [exists]
        // missed it. In a day's folder the same camera name is the same photo: keep
        // the one already there. Month and single folders keep both, to be safe.
        if (given != null && given != t.name && layout == FolderLayout.ByDay) {
            runCatching { resolver.delete(uri, null, null) }
            return@platform "${t.dir}${t.name}"
        }
        uri.toString()
    }

    override fun abort(relativePath: String) {
        val uri = pending.remove(relativePath) ?: return
        runCatching { resolver.delete(uri, null, null) }
    }

    /** Delete pending entries this app left behind (e.g. the process was killed mid-file). */
    fun sweep() {
        for (kind in Kind.entries) {
            val args = Bundle().apply {
                putString(
                    ContentResolver.QUERY_ARG_SQL_SELECTION,
                    "${MediaStore.MediaColumns.IS_PENDING} = 1 AND ${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ?",
                )
                putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, arrayOf("${kind.root()}/$folder/%"))
                putInt(MediaStore.QUERY_ARG_MATCH_PENDING, MediaStore.MATCH_INCLUDE)
            }
            runCatching {
                resolver.query(kind.collection, arrayOf(MediaStore.MediaColumns._ID), args, null)?.use { c ->
                    while (c.moveToNext()) {
                        val id = c.getLong(0)
                        resolver.delete(Uri.withAppendedPath(kind.collection, id.toString()), null, null)
                    }
                }
            }
        }
    }

}

/** MIME type from a camera file name (`.RAF` is Fujifilm's RAW). */
fun mimeOf(name: String): String = when (val ext = name.substringAfterLast('.', "").lowercase()) {
    "raf" -> "image/x-fuji-raf"
    "jpg", "jpeg" -> "image/jpeg"
    "heif", "hif", "heic" -> "image/heif"
    else -> MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "image/jpeg"
}

/** The subfolder for the core's `2026-10-17/DSCF0001.JPG`: `2026-10-17`, `2026-10` or none. */
fun FolderLayout.subfolder(relativePath: String): String {
    val day = relativePath.substringBeforeLast('/', "")
    return when (this) {
        FolderLayout.ByDay -> day
        FolderLayout.ByMonth -> day.take(7)
        FolderLayout.Flat -> ""
    }
}

/** Anything the platform throws becomes a [PlatformException] the core reports per file. */
internal inline fun <T> platform(block: () -> T): T = try {
    block()
} catch (e: PlatformException) {
    throw e
} catch (e: Exception) {
    throw PlatformException.Failed(e.message ?: e.javaClass.simpleName)
}

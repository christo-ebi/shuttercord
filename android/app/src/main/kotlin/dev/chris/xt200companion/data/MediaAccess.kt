package dev.chris.xt200companion.data

import android.Manifest
import android.content.ContentResolver
import android.content.Context
import android.content.pm.PackageManager
import android.os.Bundle
import android.provider.MediaStore

/**
 * Whether the app may see photos and videos it didn't save itself. Android hides a
 * file from an app that didn't create it, and a reinstalled app counts as another
 * app: without this, copies saved before a reinstall look missing (imported again,
 * videos can't play here). Optional; asked for from Settings or after an import
 * that ran into such copies.
 */
enum class MediaAccess {
    /** Only files this install saved. */
    None,

    /** The photos and videos the user picked (Android's "Select photos"). */
    Selected,

    /** Every photo and video. */
    All,
    ;

    companion object {
        /** What to ask for. Android offers "Select photos" as well. */
        val PERMISSIONS = arrayOf(Manifest.permission.READ_MEDIA_IMAGES, Manifest.permission.READ_MEDIA_VIDEO)

        fun of(context: Context): MediaAccess {
            fun granted(p: String) = context.checkSelfPermission(p) == PackageManager.PERMISSION_GRANTED
            return when {
                PERMISSIONS.all(::granted) -> All
                granted(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED) || PERMISSIONS.any(::granted) -> Selected
                else -> None
            }
        }
    }
}

/**
 * The camera files already in the shared `X-T200` folders (Pictures, DCIM, Movies),
 * by name and size, whoever saved them. Phone-sized copies (`_S`) and Android's
 * renamed duplicates (`NAME (1).JPG`) are left out: their size or name isn't the
 * camera file's. Sees only what [MediaAccess] allows.
 */
fun savedCameraFiles(context: Context, folder: String = "X-T200"): List<Pair<String, Long>> {
    val out = mutableListOf<Pair<String, Long>>()
    val collections = listOf(
        MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY),
        MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY),
    )
    val roots = MediaRoot.entries.flatMap { listOf(it.pictures, it.movies) }.distinct()
    val where = roots.joinToString(" OR ") { "${MediaStore.MediaColumns.RELATIVE_PATH} LIKE ?" }
    val args = roots.map { "$it/$folder/%" }.toTypedArray()
    for (collection in collections) {
        val query = Bundle().apply {
            putString(ContentResolver.QUERY_ARG_SQL_SELECTION, where)
            putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, args)
        }
        val cols = arrayOf(MediaStore.MediaColumns.DISPLAY_NAME, MediaStore.MediaColumns.SIZE)
        runCatching {
            context.contentResolver.query(collection, cols, query, null)?.use { c ->
                while (c.moveToNext()) {
                    val name = c.getString(0) ?: continue
                    if (RENAMED_OR_SMALL.matches(name)) continue
                    out += name to c.getLong(1)
                }
            }
        }
    }
    return out
}

private val RENAMED_OR_SMALL = Regex(""".*( \(\d+\)|_S)(\.[^.]*)?""")

package dev.chris.xt200companion.data

import android.content.Context
import androidx.core.content.edit
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** Light or dark. [Black] is dark with true-black surfaces, for OLED screens. */
enum class ThemeMode { System, Light, Dark, Black }

/** Where the app's colours come from. */
enum class ColorSource { Photo, Wallpaper, Preset }

/** Fixed palettes (seed colours) for [ColorSource.Preset], and the fallback before any photo. */
val PRESET_SEEDS = listOf(0xFFB5654A.toInt(), 0xFF3F7CAC.toInt(), 0xFF5B8C51.toInt(), 0xFFC9A13B.toInt())

data class Appearance(
    val mode: ThemeMode = ThemeMode.System,
    /** With [ThemeMode.System]: black instead of dark when the phone is in dark mode. */
    val blackWhenDark: Boolean = false,
    /** Run at the screen's highest refresh rate (e.g. 120 Hz) rather than the system's choice. */
    val smoothMotion: Boolean = true,
    val source: ColorSource = ColorSource.Photo,
    val preset: Int = 0,
    /** The latest photo's theme colour (ARGB), once one has been seen. */
    val photoSeed: Int? = null,
) {
    /** The seed colour for [ColorSource.Photo] and [ColorSource.Preset]. */
    val seed: Int
        get() = when (source) {
            ColorSource.Photo -> photoSeed ?: PRESET_SEEDS[0]
            else -> PRESET_SEEDS[preset.coerceIn(PRESET_SEEDS.indices)]
        }
}

/** Shared media folders that need no permission and show up in gallery apps. */
enum class MediaRoot(val pictures: String, val movies: String, val label: String) {
    Pictures("Pictures", "Movies", "Pictures"),
    Camera("DCIM", "DCIM", "Camera folder"),
}

/** Where imported files go. */
sealed interface SaveTarget {
    data class Media(val root: MediaRoot) : SaveTarget

    /** A folder the user picked with the system folder picker (a document tree). */
    data class Folder(val uri: String, val label: String) : SaveTarget
}

/** Subfolders inside the destination. */
enum class FolderLayout { ByDay, ByMonth, Flat }

/**
 * How big imported JPEGs are. [PhoneSized]: the camera's own resized copy (about
 * 2 MP), over Wi-Fi only, saved as `DSCF0001_S.JPG`; RAW files, videos and
 * anything over USB are always the originals.
 */
enum class PhotoSize(val label: String) { Original("Original"), PhoneSized("Phone-sized") }

data class Saving(
    val photos: SaveTarget = SaveTarget.Media(MediaRoot.Pictures),
    /** Null: videos go where photos go. */
    val videos: SaveTarget? = null,
    val layout: FolderLayout = FolderLayout.ByDay,
    val photoSize: PhotoSize = PhotoSize.Original,
)

/** App preferences that outlive the process. Thread-safe; read as state flows. */
class AppSettings(context: Context) {
    private val prefs = context.getSharedPreferences("app", Context.MODE_PRIVATE)

    private val _appearance = MutableStateFlow(loadAppearance())
    val appearance: StateFlow<Appearance> = _appearance.asStateFlow()

    private val _saving = MutableStateFlow(loadSaving())
    val saving: StateFlow<Saving> = _saving.asStateFlow()

    private val _icon = MutableStateFlow(enumOr(prefs.getString(KEY_ICON, null), AppIcon.TwoTone))

    /** The launcher icon chosen; [AppIcon.applyOnLeaving] puts it in place. */
    val icon: StateFlow<AppIcon> = _icon.asStateFlow()

    fun setIcon(icon: AppIcon) {
        _icon.value = icon
        prefs.edit { putString(KEY_ICON, icon.name) }
    }

    private fun loadAppearance() = Appearance(
        mode = enumOr(prefs.getString(KEY_MODE, null), ThemeMode.System),
        blackWhenDark = prefs.getBoolean(KEY_BLACK_WHEN_DARK, false),
        smoothMotion = prefs.getBoolean(KEY_SMOOTH, true),
        source = enumOr(prefs.getString(KEY_SOURCE, null), ColorSource.Photo),
        preset = prefs.getInt(KEY_PRESET, 0),
        photoSeed = if (prefs.contains(KEY_SEED)) prefs.getInt(KEY_SEED, 0) else null,
    )

    private fun loadSaving() = Saving(
        photos = decode(prefs.getString(KEY_PHOTOS, null)) ?: SaveTarget.Media(MediaRoot.Pictures),
        videos = decode(prefs.getString(KEY_VIDEOS, null)),
        layout = enumOr(prefs.getString(KEY_LAYOUT, null), FolderLayout.ByDay),
        photoSize = enumOr(prefs.getString(KEY_PHOTO_SIZE, null), PhotoSize.Original),
    )

    fun update(change: (Appearance) -> Appearance) {
        val a = change(_appearance.value)
        _appearance.value = a
        prefs.edit {
            putString(KEY_MODE, a.mode.name)
            putBoolean(KEY_BLACK_WHEN_DARK, a.blackWhenDark)
            putBoolean(KEY_SMOOTH, a.smoothMotion)
            putString(KEY_SOURCE, a.source.name)
            putInt(KEY_PRESET, a.preset)
            if (a.photoSeed != null) putInt(KEY_SEED, a.photoSeed) else remove(KEY_SEED)
        }
    }

    fun updateSaving(change: (Saving) -> Saving) {
        val s = change(_saving.value)
        _saving.value = s
        prefs.edit {
            putString(KEY_PHOTOS, encode(s.photos))
            if (s.videos != null) putString(KEY_VIDEOS, encode(s.videos)) else remove(KEY_VIDEOS)
            putString(KEY_LAYOUT, s.layout.name)
            putString(KEY_PHOTO_SIZE, s.photoSize.name)
        }
    }

    private companion object {
        const val KEY_ICON = "app_icon"
        const val KEY_MODE = "theme_mode"
        const val KEY_BLACK_WHEN_DARK = "theme_black_when_dark"
        const val KEY_SMOOTH = "smooth_motion"
        const val KEY_SOURCE = "color_source"
        const val KEY_PRESET = "color_preset"
        const val KEY_SEED = "color_seed"
        const val KEY_PHOTOS = "save_photos"
        const val KEY_VIDEOS = "save_videos"
        const val KEY_LAYOUT = "save_layout"
        const val KEY_PHOTO_SIZE = "save_photo_size"

        inline fun <reified E : Enum<E>> enumOr(name: String?, default: E): E =
            enumValues<E>().firstOrNull { it.name == name } ?: default

        fun encode(t: SaveTarget): String = when (t) {
            is SaveTarget.Media -> "media:${t.root.name}"
            is SaveTarget.Folder -> "folder:${t.label}\n${t.uri}"
        }

        fun decode(s: String?): SaveTarget? = when {
            s == null -> null
            s.startsWith("media:") -> SaveTarget.Media(enumOr(s.removePrefix("media:"), MediaRoot.Pictures))
            s.startsWith("folder:") -> s.removePrefix("folder:").split('\n', limit = 2)
                .takeIf { it.size == 2 }?.let { (label, uri) -> SaveTarget.Folder(uri, label) }
            else -> null
        }
    }
}

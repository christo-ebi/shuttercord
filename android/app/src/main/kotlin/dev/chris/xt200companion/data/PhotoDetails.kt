package dev.chris.xt200companion.data

import android.media.ExifInterface
import java.io.ByteArrayInputStream
import kotlin.math.roundToInt

/** What a photo's EXIF says about how it was taken. Every field is optional. */
data class PhotoDetails(
    val aperture: String? = null,
    val shutter: String? = null,
    val iso: String? = null,
    val focal: String? = null,
    val lens: String? = null,
    val latitude: Double? = null,
    val longitude: Double? = null,
) {
    val empty: Boolean get() = listOf(aperture, shutter, iso, focal, lens).all { it == null } && latitude == null

    companion object {
        fun read(jpeg: ByteArray): PhotoDetails? = runCatching {
            val exif = ExifInterface(ByteArrayInputStream(jpeg))
            val f = exif.getAttributeDouble(ExifInterface.TAG_F_NUMBER, 0.0)
            val t = exif.getAttributeDouble(ExifInterface.TAG_EXPOSURE_TIME, 0.0)
            val iso = exif.getAttributeInt(ExifInterface.TAG_ISO_SPEED_RATINGS, 0)
            val mm = exif.getAttributeDouble(ExifInterface.TAG_FOCAL_LENGTH, 0.0)
            val latLong = FloatArray(2).takeIf { exif.getLatLong(it) }
            PhotoDetails(
                aperture = f.takeIf { it > 0 }?.let { "f/" + (if (it % 1.0 == 0.0) it.toInt().toString() else "%.1f".format(it)) },
                shutter = t.takeIf { it > 0 }?.let { if (it >= 1) "${it.roundToInt()}s" else "1/${(1 / it).roundToInt()}" },
                iso = iso.takeIf { it > 0 }?.toString(),
                focal = mm.takeIf { it > 0 }?.let { "${it.roundToInt()}mm" },
                lens = exif.getAttribute("LensModel")?.trim()?.takeIf { it.isNotEmpty() },
                latitude = latLong?.get(0)?.toDouble(),
                longitude = latLong?.get(1)?.toDouble(),
            ).takeUnless { it.empty }
        }.getOrNull()
    }
}

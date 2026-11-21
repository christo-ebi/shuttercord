package dev.chris.xt200companion.link

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.location.altitude.AltitudeConverter
import android.util.Log
import androidx.core.content.ContextCompat
import dev.chris.xt200companion.core.GeoLocation
import java.util.concurrent.Executors
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlin.math.roundToInt

/** Location permissions: precise is asked for; approximate alone still works (coarser tags). */
val LOCATION_PERMISSIONS = arrayOf(
    Manifest.permission.ACCESS_FINE_LOCATION,
    Manifest.permission.ACCESS_COARSE_LOCATION,
)

fun Context.hasLocationPermission(): Boolean =
    LOCATION_PERMISSIONS.any { ContextCompat.checkSelfPermission(this, it) == PackageManager.PERMISSION_GRANTED }

/** The phone's location, from the platform's fused provider (or GPS / network without one). */
class PhoneLocation(private val context: Context) {
    private val manager = context.getSystemService(LocationManager::class.java)
    private val worker = Executors.newSingleThreadExecutor { Thread(it, "phone-location") }
    private val altitudes by lazy { AltitudeConverter() }

    /** Location is switched on in the phone's settings. */
    val enabled: Boolean get() = manager.isLocationEnabled

    private fun provider(): String? = when {
        manager.hasProvider(LocationManager.FUSED_PROVIDER) -> LocationManager.FUSED_PROVIDER
        manager.isProviderEnabled(LocationManager.GPS_PROVIDER) -> LocationManager.GPS_PROVIDER
        manager.isProviderEnabled(LocationManager.NETWORK_PROVIDER) -> LocationManager.NETWORK_PROVIDER
        else -> null
    }

    /**
     * Fixes as they come (the last known one first, if recent), until collection
     * stops. Empty if there is no permission or provider.
     */
    @SuppressLint("MissingPermission") // checked first
    fun updates(): Flow<Location> = callbackFlow {
        val provider = provider()
        if (!context.hasLocationPermission() || provider == null) {
            close()
            return@callbackFlow
        }
        manager.getLastKnownLocation(provider)
            ?.takeIf { System.currentTimeMillis() - it.time < RECENT_MS }
            ?.let { trySend(withSeaLevel(it)) }
        val listener = LocationListener { trySend(withSeaLevel(it)) }
        val request = android.location.LocationRequest.Builder(INTERVAL_MS)
            .setMinUpdateIntervalMillis(MIN_INTERVAL_MS)
            .setQuality(android.location.LocationRequest.QUALITY_HIGH_ACCURACY)
            .build()
        try {
            manager.requestLocationUpdates(provider, request, worker, listener)
        } catch (e: SecurityException) {
            Log.w(TAG, "location permission went away", e)
            close()
            return@callbackFlow
        }
        awaitClose { manager.removeUpdates(listener) }
    }

    /** Adds the height above sea level (the camera's unit) when the fix only has the GPS height. Runs on [worker]. */
    private fun withSeaLevel(l: Location): Location {
        if (l.hasAltitude() && !l.hasMslAltitude()) {
            runCatching { altitudes.addMslAltitudeToLocation(context, l) }
                .onFailure { Log.d(TAG, "no sea-level altitude: $it") }
        }
        return l
    }

    private companion object {
        const val TAG = "PhoneLocation"
        const val INTERVAL_MS = 15_000L
        const val MIN_INTERVAL_MS = 5_000L
        const val RECENT_MS = 2 * 60_000L
    }
}

/** For the camera: degrees, metres above sea level, fix time in Unix seconds. */
fun Location.toGeo(): GeoLocation = GeoLocation(
    latitude = latitude,
    longitude = longitude,
    altitude = when {
        hasMslAltitude() -> mslAltitudeMeters
        hasAltitude() -> altitude
        else -> 0.0
    }.roundToInt(),
    time = time / 1000,
)

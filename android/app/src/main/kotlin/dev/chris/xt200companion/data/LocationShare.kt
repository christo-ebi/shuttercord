package dev.chris.xt200companion.data

/** Location sharing with the camera, as Home shows it. */
sealed interface LocationShare {
    /** Switched off in the app. */
    data object Off : LocationShare

    /** On, but the app may not read the phone's location. */
    data object NeedsPermission : LocationShare

    /** On, but location is switched off in the phone's settings. */
    data object PhoneLocationOff : LocationShare

    /** The camera's Bluetooth is busy with something else (Wi-Fi, clock sync, pairing). */
    data object Paused : LocationShare

    data object Connecting : LocationShare

    /**
     * Connected over Bluetooth. [asked]: the camera has asked for a location on this
     * link. [haveFix]: the phone has a location to send.
     */
    data class Sharing(val asked: Boolean, val haveFix: Boolean) : LocationShare

    /** The link failed (camera off or out of range); trying again shortly. */
    data class Retrying(val message: String) : LocationShare
}

/** Sharing is wanted and allowed (the link may still be paused or retrying). */
val LocationShare.active: Boolean
    get() = this != LocationShare.Off && this != LocationShare.NeedsPermission && this != LocationShare.PhoneLocationOff

package dev.chris.xt200companion.data

import android.app.Activity
import android.app.ActivityManager
import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import android.os.PowerManager
import androidx.annotation.DrawableRes
import androidx.annotation.StyleRes
import dev.chris.xt200companion.R

/**
 * The launcher icons to choose from. Android has no API for changing an app's icon:
 * each one is an activity-alias in the manifest, and exactly one alias is enabled.
 */
enum class AppIcon(
    val label: String,
    private val alias: String,
    @param:DrawableRes val foreground: Int,
    @param:StyleRes private val splash: Int,
) {
    TwoTone("Two-tone", "IconTwoTone", R.drawable.ic_launcher_foreground, R.style.Theme_Xt_Starting),
    OneLine("One line", "IconOneLine", R.drawable.ic_launcher_line_foreground, R.style.Theme_Xt_Starting_Line);

    /** The name is spelled out: R8 renames classes in release builds, but not what the manifest declares. */
    fun component(context: Context) = ComponentName(context.packageName, "dev.chris.xt200companion.$alias")

    /** Show this icon on the splash screen from now on. */
    fun useOnSplashScreen(activity: Activity) = activity.splashScreen.setSplashScreenTheme(splash)

    companion object {
        /** The entry that is on. */
        private fun current(context: Context): AppIcon = entries.firstOrNull {
            context.packageManager.getComponentEnabledSetting(it.component(context)) ==
                PackageManager.COMPONENT_ENABLED_STATE_ENABLED
        } ?: TwoTone // as in the manifest

        /**
         * Make [icon] the launcher's, if it isn't yet. Call this as the user leaves the app:
         * Android closes a window that was opened from the entry being turned off. Skipped
         * with the screen off or another app's screen (a folder picker) on top of ours, as
         * the user would come back to a closed app; the next time will do.
         */
        fun applyOnLeaving(activity: Activity, icon: AppIcon) {
            if (current(activity) == icon || activity.isChangingConfigurations) return
            if (!activity.getSystemService(PowerManager::class.java).isInteractive) return
            val top = activity.getSystemService(ActivityManager::class.java).appTasks
                .firstOrNull { it.taskInfo?.taskId == activity.taskId }?.taskInfo?.topActivity
            if (top != null && top.packageName != activity.packageName) return
            // Both in one call, so there is never no icon, or two.
            activity.packageManager.setComponentEnabledSettings(
                entries.map {
                    PackageManager.ComponentEnabledSetting(
                        it.component(activity),
                        if (it == icon) PackageManager.COMPONENT_ENABLED_STATE_ENABLED
                        else PackageManager.COMPONENT_ENABLED_STATE_DISABLED,
                        PackageManager.DONT_KILL_APP,
                    )
                },
            )
        }
    }
}

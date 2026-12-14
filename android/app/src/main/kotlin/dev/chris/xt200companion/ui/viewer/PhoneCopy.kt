package dev.chris.xt200companion.ui.viewer

import android.app.Activity
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.MediaStore
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.chris.xt200companion.data.CameraRepository
import dev.chris.xt200companion.data.ImportState
import dev.chris.xt200companion.data.mimeOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * The phone's copy of the file (see [CameraRepository.savedCopy]), or null. Looks
 * again after each import and after a copy is deleted.
 */
@Composable
fun rememberSavedCopy(cameras: CameraRepository, handle: Int): Uri? {
    val importing by cameras.import.collectAsStateWithLifecycle()
    val changes by cameras.copiesChanged.collectAsStateWithLifecycle()
    val saved by produceState<Uri?>(null, handle, importing is ImportState.Done, changes) { value = cameras.savedCopy(handle) }
    return saved
}

/**
 * For a file already saved on the phone: share the phone's copy with another app,
 * or delete it from the phone. The camera's file is never touched. A copy in the
 * shared Pictures, DCIM or Movies folders is deleted through Android's own
 * confirmation; one in a folder the user chose, after ours.
 */
@Composable
fun PhoneCopyActions(cameras: CameraRepository, name: String, copy: Uri, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var confirm by rememberSaveable { mutableStateOf(false) }
    var failed by rememberSaveable { mutableStateOf(false) }
    val androidAsks = rememberLauncherForActivityResult(ActivityResultContracts.StartIntentSenderForResult()) {
        if (it.resultCode == Activity.RESULT_OK) cameras.copyDeleted()
    }
    Row(modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Button(
            onClick = { share(context, name, copy) },
            modifier = Modifier.weight(1f).height(ButtonDefaults.MediumContainerHeight).testTag("share-copy"),
        ) {
            Icon(Icons.Rounded.Share, contentDescription = null)
            Spacer(Modifier.width(8.dp))
            Text("Share", style = MaterialTheme.typography.titleMedium)
        }
        FilledTonalIconButton(
            onClick = {
                if (copy.authority == MediaStore.AUTHORITY) {
                    val request = MediaStore.createDeleteRequest(context.contentResolver, listOf(copy))
                    androidAsks.launch(IntentSenderRequest.Builder(request.intentSender).build())
                } else {
                    confirm = true
                }
            },
            modifier = Modifier.size(ButtonDefaults.MediumContainerHeight).testTag("delete-copy"),
        ) { Icon(Icons.Rounded.DeleteOutline, contentDescription = "Delete from phone") }
    }
    if (confirm) {
        AlertDialog(
            onDismissRequest = { confirm = false },
            title = { Text("Delete from the phone?") },
            text = { Text("$name is deleted from this phone. The camera keeps its copy.") },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirm = false
                        scope.launch {
                            val ok = withContext(Dispatchers.IO) {
                                runCatching { DocumentsContract.deleteDocument(context.contentResolver, copy) }.getOrDefault(false)
                            }
                            if (ok) cameras.copyDeleted() else failed = true
                        }
                    },
                ) { Text("Delete") }
            },
            dismissButton = { TextButton(onClick = { confirm = false }) { Text("Cancel") } },
        )
    }
    if (failed) {
        AlertDialog(
            onDismissRequest = { failed = false },
            title = { Text("Couldn't delete it") },
            text = { Text("The folder may have moved, or the app lost access to it. Choose the folder again in Settings.") },
            confirmButton = { TextButton(onClick = { failed = false }) { Text("OK") } },
        )
    }
}

/** Android's share sheet with the phone's copy; the receiving app may read just that file. */
private fun share(context: Context, name: String, copy: Uri) {
    val send = Intent(Intent.ACTION_SEND).apply {
        type = mimeOf(name)
        putExtra(Intent.EXTRA_STREAM, copy)
        // The preview in the share sheet reads the file too.
        clipData = ClipData.newRawUri(name, copy)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    context.startActivity(Intent.createChooser(send, null))
}

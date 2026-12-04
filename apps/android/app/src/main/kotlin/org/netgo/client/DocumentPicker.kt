package org.netgo.client

// The activity owns picker lifecycle; composables only signal launch/completion.
// A themed LocalContext is not necessarily an Activity.
interface DocumentPicker {
    var documentPickerActive: Boolean
    fun openDocument(launch: () -> Unit)
}

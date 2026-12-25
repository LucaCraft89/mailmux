package io.github.lucacraft89.mailmux

import android.app.Activity
import android.content.Intent
import android.os.Bundle

/**
 * The browser's way back after a sign-in. Keeps the address for the app and
 * brings it to the front as the launcher does, so there is only one of it.
 */
class SignInReturnActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        address = intent?.dataString
        // Some browsers open on top of the app: they go.
        val app = packageManager.getLaunchIntentForPackage(packageName)
        app?.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        app?.let(::startActivity)
        finish()
    }

    companion object {
        var address: String? = null
    }
}

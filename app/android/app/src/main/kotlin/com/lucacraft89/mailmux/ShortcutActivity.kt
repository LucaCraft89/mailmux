package com.lucacraft89.mailmux

import android.app.Activity
import android.os.Bundle

/** Hands what was picked on the app's icon to the app, without a second one of it. */
class ShortcutActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        intent?.action?.let { startActivity(MailWidget.shortcut(this, it)) }
        finish()
    }
}

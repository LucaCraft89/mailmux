package com.lucacraft89.mailmux

import android.app.Activity
import android.app.KeyguardManager
import android.hardware.biometrics.BiometricManager.Authenticators
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.view.WindowManager
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel

/** Asks for the fingerprint, face, PIN or pattern that opens the phone. */
class AppLock(private val activity: Activity) : MethodChannel.MethodCallHandler {
    private var pending: MethodChannel.Result? = null
    private val keyguard get() = activity.getSystemService(KeyguardManager::class.java)

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "secure" -> result.success(keyguard.isDeviceSecure)
            "ask" -> ask(call.arguments as String, result)
            "hide" -> {
                hide(call.arguments as Boolean)
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    private fun ask(title: String, result: MethodChannel.Result) {
        finish(false)
        pending = result
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val answer = object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(r: BiometricPrompt.AuthenticationResult?) = finish(result, true)
                override fun onAuthenticationError(code: Int, message: CharSequence?) = finish(result, false)
            }
            runCatching {
                BiometricPrompt.Builder(activity)
                    .setTitle(title)
                    .setAllowedAuthenticators(Authenticators.BIOMETRIC_WEAK or Authenticators.DEVICE_CREDENTIAL)
                    .build()
                    .authenticate(CancellationSignal(), activity.mainExecutor, answer)
            }.onFailure { finish(result, false) }
        } else {
            @Suppress("DEPRECATION")
            val confirm = keyguard.createConfirmDeviceCredentialIntent(title, null)
            if (confirm == null) finish(false) else activity.startActivityForResult(confirm, REQUEST)
        }
    }

    fun answered(request: Int, result: Int) {
        if (request == REQUEST) finish(result == Activity.RESULT_OK)
    }

    /** Keeps the list of recent apps from showing mail. */
    private fun hide(on: Boolean) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            activity.setRecentsScreenshotEnabled(!on)
        } else if (on) {
            activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        } else {
            activity.window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
    }

    private fun finish(of: MethodChannel.Result, ok: Boolean) {
        if (pending === of) finish(ok)
    }

    fun finish(ok: Boolean) {
        pending?.success(ok)
        pending = null
    }

    private companion object {
        const val REQUEST = 4711
    }
}

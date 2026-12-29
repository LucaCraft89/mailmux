package com.lucacraft89.mailmux

import android.os.Build
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private var speech: Speech? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        NoticePictures.register(flutterEngine.dartExecutor.binaryMessenger)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/sign_in").setMethodCallHandler { call, result ->
            if (call.method == "take") {
                result.success(SignInReturnActivity.address)
                SignInReturnActivity.address = null
            } else {
                result.notImplemented()
            }
        }
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/outside").setMethodCallHandler { call, result ->
            if (call.method == "take") {
                val request = OutsideActivity.waiting
                OutsideActivity.waiting = null
                if (request == null) result.success(null) else request.whenReady(result::success)
            } else {
                result.notImplemented()
            }
        }
        speech = Speech(this).also { MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/speech").setMethodCallHandler(it) }
        // The colour Android took from the wallpaper.
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/device_color").setMethodCallHandler { _, result ->
            result.success(if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) getColor(android.R.color.system_accent1_600).toLong() else null)
        }
        // What the launcher calls an app, by its package name.
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/apps").setMethodCallHandler { call, result ->
            if (call.method == "name") {
                val name = runCatching {
                    packageManager.getApplicationLabel(packageManager.getApplicationInfo(call.arguments as String, 0)).toString()
                }
                result.success(name.getOrNull())
            } else {
                result.notImplemented()
            }
        }
    }

    override fun onDestroy() {
        speech?.close()
        super.onDestroy()
    }
}

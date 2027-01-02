package com.lucacraft89.mailmux

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private var speech: Speech? = null
    private var widget: MethodChannel? = null
    private var print: MailPrint? = null
    private var lock: AppLock? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        // Started again after it was put away: that one is done.
        if (savedInstanceState == null) MailWidget.take(intent)
        super.onCreate(savedInstanceState)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (MailWidget.take(intent)) widget?.invokeMethod("opened", null)
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        NoticePictures.register(flutterEngine.dartExecutor.binaryMessenger)
        widget = MailWidget.register(this, flutterEngine.dartExecutor.binaryMessenger)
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
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/connection").setMethodCallHandler { call, result ->
            when (call.method) {
                "on" -> ConnectionService.turnOn(this).also { result.success(null) }
                "off" -> ConnectionService.turnOff(this).also { result.success(null) }
                "check" -> ConnectionService.check(this).also { result.success(null) }
                "unrestricted" -> result.success(getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(packageName))
                "ask_unrestricted" -> result.success(open(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:$packageName"))))
                "has_autostart" -> result.success(packageManager.resolveActivity(autostart, 0) != null)
                "autostart" -> result.success(open(autostart))
                else -> result.notImplemented()
            }
        }
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/time_zone").setMethodCallHandler { _, result ->
            result.success(java.util.TimeZone.getDefault().id)
        }
        lock = AppLock(this).also { MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/app_lock").setMethodCallHandler(it) }
        speech = Speech(this).also { MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/speech").setMethodCallHandler(it) }
        print = MailPrint(this).also { MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "mailmux/print").setMethodCallHandler(it) }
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

    /** Where Xiaomi phones say which apps may start by themselves. */
    private val autostart
        get() = Intent().setClassName("com.miui.securitycenter", "com.miui.permcenter.autostart.AutoStartManagementActivity")

    private fun open(intent: Intent) = runCatching { startActivity(intent) }.isSuccess

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        lock?.answered(requestCode, resultCode)
    }

    override fun onDestroy() {
        lock?.finish(false)
        speech?.close()
        print?.close()
        super.onDestroy()
    }
}

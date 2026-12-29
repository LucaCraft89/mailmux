package com.lucacraft89.mailmux

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.BitmapShader
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Shader
import android.graphics.Typeface
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import org.unifiedpush.flutter.connector.UnifiedPushService
import java.io.ByteArrayOutputStream

/** Gets the pushes, and gives the app that wakes up for one its pictures. */
class MailPushService : UnifiedPushService() {
    override fun getEngine(context: Context): FlutterEngine =
        super.getEngine(context).also {
            NoticePictures.register(it.dartExecutor.binaryMessenger)
            MailWidget.register(context, it.dartExecutor.binaryMessenger)
        }
}

/** Draws senders for notifications and the widget: their round picture, or a letter. */
object NoticePictures : MethodChannel.MethodCallHandler {
    private const val SIZE = 192

    fun register(messenger: BinaryMessenger) = MethodChannel(messenger, "mailmux/notice_pictures").setMethodCallHandler(this)

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        if (call.method != "avatar") return result.notImplemented()
        val out = draw(
            call.argument<ByteArray>("picture")?.let { BitmapFactory.decodeByteArray(it, 0, it.size) },
            call.argument<String>("letter").orEmpty(),
            call.argument<Number>("background")!!.toInt(),
            call.argument<Number>("foreground")!!.toInt(),
            SIZE,
        )
        val png = ByteArrayOutputStream()
        out.compress(Bitmap.CompressFormat.PNG, 100, png)
        result.success(png.toByteArray())
    }

    fun draw(picture: Bitmap?, letter: String, background: Int, foreground: Int, size: Int): Bitmap {
        val out = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(out)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        val half = size / 2f
        // Logos are drawn for light backgrounds.
        paint.color = if (picture != null) Color.WHITE else background
        canvas.drawCircle(half, half, half, paint)
        if (picture != null) {
            val scale = size.toFloat() / minOf(picture.width, picture.height)
            paint.shader = BitmapShader(picture, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP).apply {
                setLocalMatrix(Matrix().apply {
                    setScale(scale, scale)
                    postTranslate((size - picture.width * scale) / 2, (size - picture.height * scale) / 2)
                })
            }
            canvas.drawCircle(half, half, half, paint)
        } else {
            paint.color = foreground
            paint.textSize = size * 0.46f
            paint.textAlign = Paint.Align.CENTER
            paint.typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD)
            canvas.drawText(letter, half, half - (paint.ascent() + paint.descent()) / 2, paint)
        }
        return out
    }
}

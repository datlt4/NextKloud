package com.nextkloud.app

import android.graphics.Color
import android.os.Bundle
import android.view.View
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // Biểu tượng thanh trạng thái màu sáng trên nền đen
    enableEdgeToEdge(statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT))
    super.onCreate(savedInstanceState)
    // Edge-to-edge bỏ qua adjustResize: tự giữ WebView giữa thanh trạng thái và bàn phím/thanh điều hướng.
    // Trả về `insets` nguyên vẹn (không CONSUMED) để WebView vẫn nhận được thay đổi khi bàn phím đóng.
    val content = findViewById<View>(android.R.id.content)
    content.setBackgroundColor(Color.BLACK)
    ViewCompat.setOnApplyWindowInsetsListener(content) { v, insets ->
      val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
      val ime = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
      v.setPadding(bars.left, bars.top, bars.right, maxOf(ime, bars.bottom))
      insets
    }
  }
}

package com.nextkloud.app

import android.graphics.Color
import android.os.Bundle
import android.view.View
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    // WebView nằm dưới thanh trạng thái/notch: chừa chỗ bằng padding, nền đen
    WindowCompat.setDecorFitsSystemWindows(window, false)
    window.statusBarColor = Color.BLACK
    window.decorView.setBackgroundColor(Color.BLACK)
    WindowCompat.getInsetsController(window, window.decorView).isAppearanceLightStatusBars = false
    val content = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { v, insets ->
      val b = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime())
      v.setPadding(b.left, b.top, b.right, b.bottom)
      WindowInsetsCompat.CONSUMED
    }
  }
}

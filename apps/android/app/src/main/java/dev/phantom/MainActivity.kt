package dev.phantom

import android.os.Bundle
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import com.google.androidgamesdk.GameActivity

class MainActivity : GameActivity() {
    companion object {
        init {
            System.loadLibrary("phantom_mobile")
        }
    }

    external fun nativeSetInsets(top: Float, bottom: Float, left: Float, right: Float)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        ViewCompat.setOnApplyWindowInsetsListener(window.decorView) { _, insets ->
            val sys = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.ime()
            )
            nativeSetInsets(
                sys.top.toFloat(),
                sys.bottom.toFloat(),
                sys.left.toFloat(),
                sys.right.toFloat()
            )
            insets
        }
    }
}

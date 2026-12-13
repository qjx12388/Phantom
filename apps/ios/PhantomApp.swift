import UIKit

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
    ) -> Bool {
        NotificationCenter.default.addObserver(
            forName: UIResponder.keyboardWillChangeFrameNotification,
            object: nil,
            queue: .main
        ) { note in
            guard
                let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect,
                let screen = UIApplication.shared.connectedScenes
                    .compactMap({ $0 as? UIWindowScene })
                    .first
            else { return }

            let insets = screen.windows.first?.safeAreaInsets ?? .zero
            let scale = screen.screen.scale
            let kbOverlap = max(0, screen.screen.bounds.maxY - frame.minY)
            phantom_ios_set_insets(
                Float(insets.top * scale),
                Float(max(insets.bottom, kbOverlap) * scale),
                Float(insets.left * scale),
                Float(insets.right * scale)
            )
        }

        // Launch shared pure-Rust wgpu + winit UI loop on iOS main runloop.
        DispatchQueue.main.async {
            phantom_ios_main()
        }
        return true
    }
}

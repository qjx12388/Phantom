use phantom_app::set_mobile_safe_insets;

/// Updates safe-area and soft-keyboard insets (in physical pixels) from iOS/Android host shims.
pub fn update_insets(top: f32, bottom: f32, left: f32, right: f32) {
    set_mobile_safe_insets(top, bottom, left, right);
}

#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
pub extern "C" fn phantom_ios_set_insets(top: f32, bottom: f32, left: f32, right: f32) {
    set_mobile_safe_insets(top, bottom, left, right);
}

#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
pub extern "C" fn phantom_ios_main() {
    use phantom_app::{AppEvent, LaunchOptions, PhantomApp};
    use winit::event_loop::EventLoop;

    if let Ok(event_loop) = EventLoop::<AppEvent>::with_user_event().build() {
        let _ = PhantomApp::run_with_event_loop(event_loop, LaunchOptions::default());
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_phantom_MainActivity_nativeSetInsets(
    _env: *mut std::ffi::c_void,
    _this: *mut std::ffi::c_void,
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
) {
    set_mobile_safe_insets(top, bottom, left, right);
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub fn android_main(app: android_activity::AndroidApp) {
    use phantom_app::{AppEvent, LaunchOptions, PhantomApp};
    use winit::event_loop::EventLoop;
    use winit::platform::android::EventLoopBuilderExtAndroid;

    if let Ok(event_loop) = EventLoop::<AppEvent>::with_user_event()
        .with_android_app(app)
        .build()
    {
        let _ = PhantomApp::run_with_event_loop(event_loop, LaunchOptions::default());
    }
}

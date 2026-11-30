pub fn compiled_backend_summary() -> String {
    format!(
        "cpal={}, rodio={}, rustysynth={}",
        std::any::type_name::<cpal::Stream>(),
        std::any::type_name::<rodio::OutputStream>(),
        std::any::type_name::<rustysynth::SoundFont>(),
    )
}

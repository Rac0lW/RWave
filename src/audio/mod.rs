pub mod capture;
pub mod cue;
pub mod decode;
pub mod duck;
pub mod resample;

/// Averages interleaved frames to one channel.
pub fn downmix(interleaved: &[f32], channels: usize) -> impl Iterator<Item = f32> + '_ {
    let channels = channels.max(1);
    interleaved
        .chunks_exact(channels)
        .map(move |frame| frame.iter().sum::<f32>() / channels as f32)
}

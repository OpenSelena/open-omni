
use crate::args::{AudioFormat, VideoFormat};
pub const AUDIO_CYCLE_ORDER: [AudioFormat; 9] = [AudioFormat::Mp3, AudioFormat::Flac, AudioFormat::Opus, AudioFormat::Best, AudioFormat::M4a, AudioFormat::Aac, AudioFormat::Wav, AudioFormat::Alac, AudioFormat::Vorbis];
pub const VIDEO_CYCLE_ORDER: [VideoFormat; 3] = [VideoFormat::Mp4, VideoFormat::Mkv, VideoFormat::Webm];
pub fn get_next_audio_format(current: AudioFormat) -> AudioFormat { match AUDIO_CYCLE_ORDER.iter().position(|&f| f == current) { Some(i) => AUDIO_CYCLE_ORDER[(i+1)%AUDIO_CYCLE_ORDER.len()], None => AUDIO_CYCLE_ORDER[0] } }
pub fn get_next_video_format(current: VideoFormat) -> VideoFormat { match VIDEO_CYCLE_ORDER.iter().position(|&f| f == current) { Some(i) => VIDEO_CYCLE_ORDER[(i+1)%VIDEO_CYCLE_ORDER.len()], None => VIDEO_CYCLE_ORDER[0] } }

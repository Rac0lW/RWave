//! Volume and mute of an output device through CoreAudio.
use crate::audio::duck::Output;
use anyhow::{Context, Result, bail};
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectID, AudioObjectIsPropertySettable,
    AudioObjectPropertyAddress, AudioObjectSetPropertyData, kAudioDevicePropertyDeviceUID,
    kAudioDevicePropertyMute, kAudioDevicePropertyScopeOutput,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyTranslateUIDToDevice,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject,
};
use objc2_core_foundation::{CFRetained, CFString};
use std::ffi::c_void;
use std::ptr::{NonNull, null};

/// `kAudioHardwareServiceDeviceProperty_VirtualMainVolume`: the volume the system slider shows.
const VIRTUAL_MAIN_VOLUME: u32 = u32::from_be_bytes(*b"vmvc");

pub struct OutputDevice {
    id: AudioObjectID,
    uid: String,
}

fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    }
}

/// Property types that are valid for any bit pattern CoreAudio may write.
trait Plain: Copy + Default {}
impl Plain for u32 {}
impl Plain for f32 {}

fn get<T: Plain>(
    object: AudioObjectID,
    mut address: AudioObjectPropertyAddress,
    qualifier: Option<&CFString>,
) -> Result<T> {
    let mut value = T::default();
    // SAFETY: every pointer refers to a live local; `size` bounds the write to `value`, and any
    // bit pattern is a valid `Plain`.
    unsafe {
        get_raw(
            object,
            &mut address,
            qualifier,
            (&raw mut value).cast(),
            size_of::<T>(),
        )?
    };
    Ok(value)
}

unsafe fn get_raw(
    object: AudioObjectID,
    address: &mut AudioObjectPropertyAddress,
    qualifier: Option<&CFString>,
    out: *mut c_void,
    size: usize,
) -> Result<()> {
    let mut size = size as u32;
    let qualifier_ref: *const CFString = qualifier.map_or(null(), |q| q);
    let (qualifier_size, qualifier_data) = match qualifier {
        Some(_) => (
            size_of::<*const CFString>() as u32,
            (&raw const qualifier_ref).cast(),
        ),
        None => (0, null()),
    };
    // SAFETY: the caller guarantees that `out` is valid for `size` bytes.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(address),
            qualifier_size,
            qualifier_data,
            NonNull::from(&mut size),
            NonNull::new(out).context("null output pointer")?,
        )
    };
    if status != 0 {
        bail!("CoreAudio error {status}");
    }
    Ok(())
}

impl OutputDevice {
    pub fn default_output() -> Result<Self> {
        let id: u32 = get(
            kAudioObjectSystemObject as u32,
            address(
                kAudioHardwarePropertyDefaultOutputDevice,
                kAudioObjectPropertyScopeGlobal,
            ),
            None,
        )?;
        if id == 0 {
            bail!("there is no output device");
        }
        let mut uid: *mut CFString = std::ptr::null_mut();
        let mut uid_address = address(
            kAudioDevicePropertyDeviceUID,
            kAudioObjectPropertyScopeGlobal,
        );
        // SAFETY: the property is a CFStringRef that the caller must release.
        let uid = unsafe {
            get_raw(
                id,
                &mut uid_address,
                None,
                (&raw mut uid).cast(),
                size_of::<*mut CFString>(),
            )?;
            CFRetained::from_raw(NonNull::new(uid).context("the output device has no UID")?)
        };
        Ok(Self {
            id,
            uid: uid.to_string(),
        })
    }

    pub fn by_uid(uid: &str) -> Option<Self> {
        let id: u32 = get(
            kAudioObjectSystemObject as u32,
            address(
                kAudioHardwarePropertyTranslateUIDToDevice,
                kAudioObjectPropertyScopeGlobal,
            ),
            Some(&CFString::from_str(uid)),
        )
        .ok()?;
        (id != 0).then(|| Self {
            id,
            uid: uid.to_owned(),
        })
    }

    /// Reads an output property, if the device has it and lets us change it.
    fn get_settable<T: Plain>(&self, selector: u32) -> Option<T> {
        let mut property = address(selector, kAudioDevicePropertyScopeOutput);
        let mut settable = 0u8;
        // SAFETY: both pointers refer to live locals of the expected types.
        let status = unsafe {
            AudioObjectIsPropertySettable(
                self.id,
                NonNull::from(&mut property),
                NonNull::from(&mut settable),
            )
        };
        if status != 0 || settable == 0 {
            return None;
        }
        get(self.id, property, None).ok()
    }

    fn set<T: Plain>(&self, selector: u32, mut value: T) -> Result<()> {
        let mut property = address(selector, kAudioDevicePropertyScopeOutput);
        // SAFETY: the data pointer and size describe `value`.
        let status = unsafe {
            AudioObjectSetPropertyData(
                self.id,
                NonNull::from(&mut property),
                0,
                null(),
                size_of::<T>() as u32,
                NonNull::from(&mut value).cast(),
            )
        };
        if status != 0 {
            bail!("CoreAudio error {status}");
        }
        Ok(())
    }
}

impl Output for OutputDevice {
    fn uid(&self) -> &str {
        &self.uid
    }

    fn volume(&self) -> Option<f32> {
        self.get_settable(VIRTUAL_MAIN_VOLUME)
    }

    fn set_volume(&self, volume: f32) -> Result<()> {
        self.set(VIRTUAL_MAIN_VOLUME, volume)
    }

    fn muted(&self) -> Option<bool> {
        self.get_settable::<u32>(kAudioDevicePropertyMute)
            .map(|m| m != 0)
    }

    fn set_muted(&self, muted: bool) -> Result<()> {
        self.set(kAudioDevicePropertyMute, u32::from(muted))
    }
}

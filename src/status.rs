//! What the right end of a taskbar tells: network, sound and battery.
//!
//! All of it is read on a thread of its own, when Windows says that something
//! changed and otherwise twice a minute.

use std::{sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender}, time::Duration};
use windows::{
    core::{w, Result, HSTRING, PCWSTR},
    Networking::Connectivity::*,
    Win32::{
        Foundation::PROPERTYKEY,
        Media::Audio::{Endpoints::*, *},
        System::{Com::*, Power::*, Registry::*},
    },
};
use windows_core::implement;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Network {
    #[default]
    Offline,
    Airplane,
    Cable,
    /// How many of four bars, and whether it leads anywhere.
    Wifi { bars: u8, online: bool },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub plugged: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub network: Network,
    /// What the network calls itself.
    pub name: String,
    pub volume: Option<Volume>,
    pub battery: Option<Battery>,
}

enum Event {
    Look,
    /// There are other speakers now.
    Speakers,
}

#[implement(IAudioEndpointVolumeCallback)]
struct Turned(Sender<Event>);

impl IAudioEndpointVolumeCallback_Impl for Turned_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        let _ = self.0.send(Event::Look);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct Swapped(Sender<Event>);

impl IMMNotificationClient_Impl for Swapped_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            let _ = self.0.send(Event::Speakers);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// The default speakers, and the ear on them.
struct Speakers {
    volume: IAudioEndpointVolume,
    ear: IAudioEndpointVolumeCallback,
}

impl Speakers {
    fn find(all: &IMMDeviceEnumerator, tx: &Sender<Event>) -> Option<Self> {
        unsafe {
            let volume: IAudioEndpointVolume =
                all.GetDefaultAudioEndpoint(eRender, eConsole).ok()?.Activate(CLSCTX_ALL, None).ok()?;
            let ear: IAudioEndpointVolumeCallback = Turned(tx.clone()).into();
            volume.RegisterControlChangeNotify(&ear).ok()?;
            Some(Speakers { volume, ear })
        }
    }

    fn read(&self) -> Option<Volume> {
        unsafe {
            let level = self.volume.GetMasterVolumeLevelScalar().ok()?;
            let muted = self.volume.GetMute().ok()?.as_bool();
            Some(Volume { percent: (level * 100.0).round() as u8, muted })
        }
    }
}

impl Drop for Speakers {
    fn drop(&mut self) {
        unsafe {
            let _ = self.volume.UnregisterControlChangeNotify(&self.ear);
        }
    }
}

fn airplane() -> bool {
    let key = w!("SYSTEM\\CurrentControlSet\\Control\\RadioManagement\\SystemRadioState");
    let (mut on, mut size) = (0u32, 4u32);
    let got = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key, PCWSTR::null(), RRF_RT_REG_DWORD, None, Some(&mut on as *mut _ as _), Some(&mut size))
    };
    got.is_ok() && on == 1
}

fn network() -> (Network, String) {
    let none = || (if airplane() { Network::Airplane } else { Network::Offline }, String::new());
    let Ok(p) = NetworkInformation::GetInternetConnectionProfile() else { return none() };
    let level = p.GetNetworkConnectivityLevel().unwrap_or_default();
    if level == NetworkConnectivityLevel::None {
        return none();
    }
    let name = p.ProfileName().unwrap_or_else(|_| HSTRING::new()).to_string();
    if !p.IsWlanConnectionProfile().unwrap_or(false) {
        return (Network::Cable, name);
    }
    // Windows counts to five, its own icon to four.
    let five = p.GetSignalBars().and_then(|b| b.Value()).unwrap_or(5).min(5);
    let bars = (five * 4).div_ceil(5).max(1);
    (Network::Wifi { bars, online: level == NetworkConnectivityLevel::InternetAccess }, name)
}

fn battery() -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    // 128: there is none. 255: no idea.
    (s.BatteryFlag & 128 == 0 && s.BatteryLifePercent <= 100)
        .then_some(Battery { percent: s.BatteryLifePercent, plugged: s.ACLineStatus == 1 })
}

/// Asks the thread to look again, for what Windows tells only to windows.
#[derive(Clone)]
pub struct Watch(Sender<Event>);

impl Watch {
    pub fn look(&self) {
        let _ = self.0.send(Event::Look);
    }
}

/// `tell` is called from another thread, and only when something is different.
pub fn watch(tell: impl Fn(Status) + Send + 'static) -> Watch {
    let (tx, rx) = channel();
    let watch = Watch(tx.clone());
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        run(&tx, &rx, tell);
    });
    watch
}

fn run(tx: &Sender<Event>, rx: &Receiver<Event>, tell: impl Fn(Status)) {
    let all: Option<IMMDeviceEnumerator> = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
    let ear: IMMNotificationClient = Swapped(tx.clone()).into();
    if let Some(all) = &all {
        unsafe {
            let _ = all.RegisterEndpointNotificationCallback(&ear);
        }
    }
    let connected = tx.clone();
    let _ = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(move |_| {
        let _ = connected.send(Event::Look);
        Ok(())
    }));
    let find = || all.as_ref().and_then(|a| Speakers::find(a, tx));
    let mut speakers = find();
    let mut last = None;
    loop {
        let (network, name) = network();
        let now = Status { network, name, volume: speakers.as_ref().and_then(Speakers::read), battery: battery() };
        if last.as_ref() != Some(&now) {
            tell(now.clone());
            last = Some(now);
        }
        let mut news = match rx.recv_timeout(Duration::from_secs(30)) {
            Err(RecvTimeoutError::Disconnected) => return,
            other => other.ok(),
        };
        // Turning a knob makes for a flood of them.
        while let Some(e) = news {
            if matches!(e, Event::Speakers) {
                speakers = find();
            }
            news = rx.try_recv().ok();
        }
    }
}

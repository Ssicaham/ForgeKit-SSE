//! Звук в программе: прослушать, записать с микрофона, сжать, создать губы.
//!
//! Устройством владеет отдельный поток: окно только просит и смотрит, что сейчас происходит. Сжатый звук игры (xWMA)
//! разбирает декодер Windows. Сжимает его и создаёт губы программа из установленного Creation Kit.
use anyhow::{ensure, Context as _, Result};
use fk_core::env::subdir;
use fk_model::sound::{self, Pcm};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Прочитать любой звук игры; вместе с ним — губы, если они внутри `.fuz`.
pub fn decode(b: &[u8], tools: Option<&Tools>) -> Result<(Pcm, Vec<u8>)> {
    if b.starts_with(b"FUZE") {
        let f = sound::fuz(b)?;
        return Ok((decode(f.sound, tools)?.0, f.lip.to_vec()));
    }
    let w = sound::riff(b)?;
    if w.format != sound::XWMA { return Ok((w.pcm()?, vec![])) }
    let own = dev::xwma(&w);
    match (own, tools.and_then(|t| t.squeeze.as_ref().map(|_| t))) {
        (Ok(p), _) => Ok((p, vec![])),
        (Err(_), Some(t)) => Ok((t.expand(b)?, vec![])),
        (Err(e), None) => Err(e),
    }
}

/// Программы из Creation Kit. Свои копии лежат в рабочей папке: рядом с собой они пишут, а папку игры трогать нельзя.
#[derive(Clone, Debug)]
pub struct Tools {
    pub squeeze: Option<PathBuf>,
    pub lips: Option<PathBuf>,
    pub work: PathBuf,
}
/// Одна запись и один вызов за раз: имена временных файлов у программ CK постоянные.
static BUSY: Mutex<()> = Mutex::new(());

/// Языки, которые понимает LipGenerator.
pub const TONGUES: [&str; 7] = ["USEnglish", "French", "German", "Spanish", "Italian", "Korean", "Japanese"];

impl Tools {
    pub fn find(data: &Path, work: PathBuf) -> Tools {
        let game = data.parent().unwrap_or(data);
        let t = subdir(game, "Tools");
        let is = |p: PathBuf| p.is_file().then_some(p);
        Tools { squeeze: is(subdir(&subdir(&t, "Audio"), "xwmaencode.exe")), lips: is(subdir(&subdir(&subdir(&t, "LipGen"), "LipGenerator"), "LipGenerator.exe")), work }
    }
    fn call(&self, exe: &Path, args: &[String]) -> Result<String> {
        let mut c = std::process::Command::new(exe);
        c.args(args).current_dir(&self.work).stdin(std::process::Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
        let o = c.output().with_context(|| tf!("не запускается {}", exe.display()))?;
        Ok(format!("{}{}", fk_core::strings::decode(&o.stdout), fk_core::strings::decode(&o.stderr)).trim().to_string())
    }
    /// Дать программе файл и забрать то, что она записала.
    fn make(&self, exe: &Path, input: (&str, &[u8]), out: &str, args: &[String]) -> Result<Vec<u8>> {
        std::fs::create_dir_all(&self.work)?;
        let (from, to) = (self.work.join(input.0), self.work.join(out));
        let _ = std::fs::remove_file(&to);
        std::fs::write(&from, input.1)?;
        let said = self.call(exe, args)?;
        let b = std::fs::read(&to);
        let _ = (std::fs::remove_file(&from), std::fs::remove_file(&to));
        let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(t!("без пояснений")).to_string();
        let b = b.map_err(|_| anyhow::anyhow!(tf!("{} не создал файл: {last}", exe.file_name().unwrap_or_default().to_string_lossy())))?;
        ensure!(!b.is_empty(), tf!("{} записал пустой файл: {last}", exe.display()));
        Ok(b)
    }
    /// Сжать, как озвучку игры: один канал, 44 100 Гц, 32 кбит/с.
    pub fn squeeze(&self, p: &Pcm) -> Result<Vec<u8>> {
        let exe = self.squeeze.as_ref().context(t!("нет xwmaencode.exe: он ставится вместе с Creation Kit, папка Tools\\Audio"))?;
        let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        let b = self.make(exe, ("fk_in.wav", &resample(&p.mono(), 44100).wav()), "fk_out.xwm", &["-b".into(), "32000".into(), "fk_in.wav".into(), "fk_out.xwm".into()])?;
        ensure!(sound::riff(&b)?.format == sound::XWMA, t!("xwmaencode записал не xWMA"));
        Ok(b)
    }
    fn expand(&self, b: &[u8]) -> Result<Pcm> {
        let exe = self.squeeze.as_ref().context(t!("нет xwmaencode.exe"))?;
        let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        sound::riff(&self.make(exe, ("fk_in.xwm", b), "fk_out.wav", &["fk_in.xwm".into(), "fk_out.wav".into()])?)?.pcm()
    }
    /// Губы по звуку и тексту. `tongue` — из `TONGUES`, `force` — насколько широко открывается рот.
    pub fn lips(&self, p: &Pcm, text: &str, tongue: &str, force: f32) -> Result<Vec<u8>> {
        let exe = self.lips.as_ref().context(t!("нет LipGenerator.exe: он ставится вместе с Creation Kit, папка Tools\\LipGen"))?;
        let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        // Программа ищет свои данные и пишет временный звук рядом с собой, поэтому работает её копия.
        std::fs::create_dir_all(&self.work)?;
        for n in ["LipGenerator.exe", "FonixData.cdf"] {
            let (from, to) = (exe.with_file_name(n), self.work.join(n));
            let size = |p: &Path| std::fs::metadata(p).ok().map(|m| m.len());
            if size(&to).is_none() || size(&from) != size(&to) { std::fs::copy(&from, &to).with_context(|| tf!("не копируется {}", from.display()))?; }
        }
        let text = plain(text);
        ensure!(text.chars().any(|c| c.is_alphabetic()), t!("у ответа нет текста, по которому строить губы"));
        let mut a = vec!["fk_lip.wav".to_string(), text];
        if tongue != TONGUES[0] { a.push(format!("-Language:{tongue}")) }
        if (force - 1.0).abs() > 0.01 { a.push(format!("-GestureExaggeration:{force:.1}")) }
        let b = self.make(&self.work.join("LipGenerator.exe"), ("fk_lip.wav", &p.mono().wav()), "fk_lip.lip", &a)?;
        // У губ игры первое число — версия 1.
        ensure!(b.len() > 16 && b[..4] == [1, 0, 0, 0], t!("LipGenerator записал незнакомый файл"));
        Ok(b)
    }
}
/// Текст для LipGenerator: он знает только латиницу и простые знаки. Кириллица передаётся по звучанию.
pub fn plain(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        let low = c.to_lowercase().next().unwrap_or(c);
        let r = match low {
            'а' => "a", 'б' => "b", 'в' => "v", 'г' | 'ґ' => "g", 'д' => "d", 'е' | 'э' | 'є' => "e", 'ё' => "yo", 'ж' => "zh", 'з' => "z", 'и' | 'і' => "ee", 'й' => "y", 'к' => "k", 'л' => "l", 'м' => "m", 'н' => "n",
            'о' => "o", 'п' => "p", 'р' => "r", 'с' => "s", 'т' => "t", 'у' => "oo", 'ў' => "w", 'ф' => "f", 'х' => "h", 'ц' => "ts", 'ч' => "ch", 'ш' => "sh", 'щ' => "sch", 'ы' => "i", 'ь' | 'ъ' => "", 'ю' => "yoo", 'я' => "ya", 'ї' => "yee",
            '“' | '”' | '«' | '»' | '"' | '\n' | '\r' | '\t' => " ", '’' | '‘' => "'", '—' | '–' => " - ", '…' => "...",
            _ => { o.push(c); continue }
        };
        o.push_str(r);
    }
    // Ремарки в скобках не произносятся, а дефис в начале программа приняла бы за ключ.
    let mut out = String::new();
    let mut deep = 0;
    for c in o.chars() { match c { '(' | '[' | '<' => deep += 1, ')' | ']' | '>' => { deep = 0i32.max(deep - 1) } _ if deep == 0 => out.push(c), _ => {} } }
    out.split_whitespace().collect::<Vec<_>>().join(" ").trim_start_matches(['-', ' ']).to_string()
}
/// Другая частота: значения между отсчётами берутся по прямой.
pub fn resample(p: &Pcm, rate: u32) -> Pcm {
    if p.rate == rate || p.data.is_empty() { return p.clone() }
    let c = p.channels as usize;
    let frames = p.data.len() / c;
    let n = (frames as u64 * rate as u64 / p.rate as u64) as usize;
    let mut data = Vec::with_capacity(n * c);
    for i in 0..n {
        let x = i as f64 * p.rate as f64 / rate as f64;
        let (a, f) = (x as usize, x.fract());
        for k in 0..c {
            let at = |j: usize| p.data[j.min(frames - 1) * c + k] as f64;
            data.push((at(a) * (1.0 - f) + at(a + 1) * f) as i16);
        }
    }
    Pcm { rate, data, ..*p }
}

/// Что сейчас слышно.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    /// Что играет: путь или имя, которое дало окно.
    pub what: Option<String>,
    pub at: f32,
    pub len: f32,
    /// Идёт запись: секунд и громкость сейчас.
    pub recording: Option<(f32, f32)>,
    pub error: Option<String>,
}
type Load = Box<dyn FnOnce() -> Result<Pcm> + Send>;
enum Cmd {
    Play(String, Load),
    Stop,
    Record(Option<u32>),
    Finish(Sender<Result<Pcm>>),
}
/// Проигрыватель и магнитофон. Поток закрывается вместе с ним.
pub struct Audio {
    tx: Sender<Cmd>,
    now: Arc<Mutex<Now>>,
}
/// Дольше записывать незачем: реплики короче, а забытый микрофон съел бы память.
const LONGEST: f32 = 300.0;

impl Audio {
    pub fn new(wake: impl Fn() + Send + 'static) -> Audio {
        let (tx, rx) = channel::<Cmd>();
        let now = Arc::new(Mutex::new(Now::default()));
        let shared = now.clone();
        std::thread::spawn(move || {
            let mut out: Option<(dev::Out, Pcm)> = None;
            let mut inp: Option<(dev::In, Vec<i16>)> = None;
            let put = |f: &mut dyn FnMut(&mut Now)| { f(&mut shared.lock().unwrap()); wake() };
            loop {
                let cmd = if out.is_some() || inp.is_some() { rx.recv_timeout(Duration::from_millis(40)) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
                match cmd {
                    Err(RecvTimeoutError::Disconnected) => return,
                    Ok(Cmd::Play(name, load)) => {
                        out = None;
                        put(&mut |n| *n = Now { what: Some(name.clone()), ..Now::default() });
                        match load().and_then(|p| Ok((dev::Out::open(&p)?, p))) {
                            Ok((d, p)) => { put(&mut |n| n.len = p.seconds()); out = Some((d, p)) }
                            Err(e) => put(&mut |n| (n.what, n.error) = (None, Some(format!("{e:#}")))),
                        }
                    }
                    Ok(Cmd::Stop) => { out = None; put(&mut |n| n.what = None) }
                    Ok(Cmd::Record(d)) => {
                        out = None;
                        match dev::In::open(d) {
                            Ok(d) => { inp = Some((d, vec![])); put(&mut |n| *n = Now { recording: Some((0.0, 0.0)), ..Now::default() }) }
                            Err(e) => put(&mut |n| *n = Now { error: Some(format!("{e:#}")), ..Now::default() }),
                        }
                    }
                    Ok(Cmd::Finish(back)) => {
                        let r = inp.take().context(t!("запись не шла")).and_then(|(mut d, mut v)| { v.extend(d.finish()); ensure!(!v.is_empty(), t!("микрофон ничего не дал")); Ok(Pcm { rate: dev::RATE, channels: 1, data: v }) });
                        let _ = back.send(r);
                        put(&mut |n| n.recording = None);
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                }
                if let Some((d, p)) = &out {
                    let (at, end) = (d.at() as f32 / p.rate as f32, d.done());
                    if end { out = None }
                    put(&mut |n| { n.at = at; if end { n.what = None } });
                }
                if let Some((d, v)) = &mut inp {
                    let new = d.take();
                    let loud = new.iter().map(|x| x.unsigned_abs()).max();
                    v.extend(new);
                    let t = v.len() as f32 / dev::RATE as f32;
                    put(&mut |n| if let Some(r) = &mut n.recording { *r = (t, loud.map_or(r.1, |l| l as f32 / 32768.0)) });
                    if t > LONGEST { let _ = d.pause(); }
                }
            }
        });
        Audio { tx, now }
    }
    pub fn play(&self, name: &str, load: impl FnOnce() -> Result<Pcm> + Send + 'static) {
        let _ = self.tx.send(Cmd::Play(name.into(), Box::new(load)));
    }
    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }
    pub fn record(&self, device: Option<u32>) {
        let _ = self.tx.send(Cmd::Record(device));
    }
    /// Закончить запись; звук придёт в ответ.
    pub fn finish(&self) -> std::sync::mpsc::Receiver<Result<Pcm>> {
        let (tx, rx) = channel();
        let _ = self.tx.send(Cmd::Finish(tx));
        rx
    }
    pub fn now(&self) -> Now {
        self.now.lock().unwrap().clone()
    }
    pub fn forget_error(&self) {
        self.now.lock().unwrap().error = None;
    }
}
/// Сколько устройств могут играть звук.
pub fn speakers() -> u32 {
    dev::speakers()
}
/// Микрофоны по порядку номеров.
pub fn microphones() -> Vec<String> {
    dev::microphones()
}

#[cfg(windows)]
mod dev {
    use super::*;
    use std::cell::{Cell, UnsafeCell};
    use std::mem::ManuallyDrop;
    use windows::core::{implement, GUID, PSTR};
    use windows::Win32::Foundation::E_POINTER;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::Media::DxMediaObjects::*;
    use windows::Win32::Media::{MMTIME, TIME_SAMPLES};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

    pub const RATE: u32 = 44100;
    const HEAD: u32 = std::mem::size_of::<WAVEHDR>() as u32;
    fn format(rate: u32, channels: u16) -> WAVEFORMATEX {
        WAVEFORMATEX { wFormatTag: 1, nChannels: channels, nSamplesPerSec: rate, nAvgBytesPerSec: rate * channels as u32 * 2, nBlockAlign: channels * 2, wBitsPerSample: 16, cbSize: 0 }
    }
    fn check(code: u32, what: &str) -> Result<()> {
        if code == 0 { return Ok(()) }
        let mut t = [0u16; 256];
        unsafe { waveOutGetErrorTextW(code, &mut t) };
        let t = String::from_utf16_lossy(&t[..t.iter().position(|c| *c == 0).unwrap_or(0)]);
        anyhow::bail!("{what}: {}", if t.is_empty() { tf!("ошибка {code}") } else { t })
    }
    /// Кусок памяти, который читает или наполняет звуковая карта. Пока он у неё, место в памяти меняться не должно.
    struct Block { head: Box<WAVEHDR>, _data: Vec<i16> }
    impl Block {
        fn new(mut data: Vec<i16>) -> Block {
            let head = Box::new(WAVEHDR { lpData: PSTR(data.as_mut_ptr() as *mut u8), dwBufferLength: data.len() as u32 * 2, ..Default::default() });
            Block { head, _data: data }
        }
        fn done(&self) -> bool { unsafe { std::ptr::addr_of!(self.head.dwFlags).read_unaligned() & WHDR_DONE != 0 } }
    }

    pub struct Out { h: HWAVEOUT, b: Block }
    impl Out {
        pub fn open(p: &Pcm) -> Result<Out> {
            ensure!(!p.data.is_empty(), t!("звук пуст"));
            ensure!(p.data.len() < 1 << 30, t!("звук слишком длинный"));
            let mut h = HWAVEOUT::default();
            unsafe { check(waveOutOpen(Some(&mut h), WAVE_MAPPER, &format(p.rate, p.channels), None, None, CALLBACK_NULL), t!("звук не открывается"))? };
            let mut o = Out { h, b: Block::new(p.data.clone()) };
            unsafe {
                check(waveOutPrepareHeader(h, &mut *o.b.head, HEAD), t!("звук не готовится"))?;
                check(waveOutWrite(h, &mut *o.b.head, HEAD), t!("звук не проигрывается"))?;
            }
            Ok(o)
        }
        /// Сколько отсчётов уже прозвучало.
        pub fn at(&self) -> u64 {
            let mut t = MMTIME { wType: TIME_SAMPLES, ..Default::default() };
            unsafe { if waveOutGetPosition(self.h, &mut t, std::mem::size_of::<MMTIME>() as u32) == 0 && t.wType == TIME_SAMPLES { t.u.sample as u64 } else { 0 } }
        }
        pub fn done(&self) -> bool { self.b.done() }
    }
    impl Drop for Out {
        fn drop(&mut self) { unsafe { waveOutReset(self.h); waveOutUnprepareHeader(self.h, &mut *self.b.head, HEAD); waveOutClose(self.h); } }
    }

    pub struct In { h: HWAVEIN, b: std::collections::VecDeque<Block>, paused: bool }
    impl In {
        pub fn open(device: Option<u32>) -> Result<In> {
            ensure!(unsafe { waveInGetNumDevs() } > 0, t!("микрофон не найден"));
            let mut h = HWAVEIN::default();
            unsafe { check(waveInOpen(Some(&mut h), device.unwrap_or(WAVE_MAPPER), &format(RATE, 1), None, None, CALLBACK_NULL), t!("микрофон не открывается"))? };
            let mut i = In { h, b: Default::default(), paused: false };
            // Восемь кусков по десятой секунды: задержка окна запись не прервёт.
            for _ in 0..8 { i.give(Block::new(vec![0; RATE as usize / 10]))? }
            unsafe { check(waveInStart(h), t!("запись не начинается"))? };
            Ok(i)
        }
        fn give(&mut self, mut b: Block) -> Result<()> {
            unsafe {
                check(waveInPrepareHeader(self.h, &mut *b.head, HEAD), t!("запись не готовится"))?;
                let r = waveInAddBuffer(self.h, &mut *b.head, HEAD);
                if r != 0 { waveInUnprepareHeader(self.h, &mut *b.head, HEAD); check(r, t!("запись прервалась"))? }
            }
            self.b.push_back(b);
            Ok(())
        }
        fn full(&mut self) -> Option<Vec<i16>> {
            if !self.b.front()?.done() { return None }
            let mut b = self.b.pop_front()?;
            unsafe { waveInUnprepareHeader(self.h, &mut *b.head, HEAD) };
            let n = b.head.dwBytesRecorded as usize / 2;
            Some(b._data[..n.min(b._data.len())].to_vec())
        }
        pub fn take(&mut self) -> Vec<i16> {
            let mut v = vec![];
            while let Some(x) = self.full() {
                v.extend(x);
                if !self.paused && self.give(Block::new(vec![0; RATE as usize / 10])).is_err() { break }
            }
            v
        }
        pub fn pause(&mut self) -> Result<()> {
            if std::mem::replace(&mut self.paused, true) { return Ok(()) }
            check(unsafe { waveInStop(self.h) }, t!("запись не останавливается"))
        }
        pub fn finish(&mut self) -> Vec<i16> {
            self.paused = true;
            // Сброс отдаёт все куски, включая начатый.
            unsafe { waveInReset(self.h) };
            let mut v = vec![];
            while let Some(x) = self.full() { v.extend(x) }
            v
        }
    }
    impl Drop for In {
        fn drop(&mut self) {
            unsafe { waveInReset(self.h) };
            for b in &mut self.b { unsafe { waveInUnprepareHeader(self.h, &mut *b.head, HEAD) }; }
            unsafe { waveInClose(self.h) };
        }
    }
    pub fn speakers() -> u32 { unsafe { waveOutGetNumDevs() } }
    pub fn microphones() -> Vec<String> {
        (0..unsafe { waveInGetNumDevs() }).map(|i| {
            let mut c = WAVEINCAPSW::default();
            unsafe { waveInGetDevCapsW(i as usize, &mut c, std::mem::size_of::<WAVEINCAPSW>() as u32) };
            let n = c.szPname;
            String::from_utf16_lossy(&n[..n.iter().position(|c| *c == 0).unwrap_or(n.len())])
        }).collect()
    }

    /// Память для декодера: он читает и пишет её через этот объект.
    #[implement(IMediaBuffer)]
    struct Mem { d: UnsafeCell<Vec<u8>>, n: Cell<u32> }
    impl IMediaBuffer_Impl for Mem_Impl {
        fn SetLength(&self, n: u32) -> windows::core::Result<()> { self.n.set(n.min(unsafe { (*self.d.get()).len() } as u32)); Ok(()) }
        fn GetMaxLength(&self) -> windows::core::Result<u32> { Ok(unsafe { (*self.d.get()).len() } as u32) }
        fn GetBufferAndLength(&self, p: *mut *mut u8, n: *mut u32) -> windows::core::Result<()> {
            if p.is_null() && n.is_null() { return Err(E_POINTER.into()) }
            unsafe {
                if !p.is_null() { *p = (*self.d.get()).as_mut_ptr() }
                if !n.is_null() { *n = self.n.get() }
            }
            Ok(())
        }
    }
    const WMA_DECODER: GUID = GUID::from_u128(0x2eeb4adf_4578_4d10_bca7_bb955f56320a);
    const AUDIO: GUID = GUID::from_u128(0x73647561_0000_0010_8000_00aa00389b71);
    const WAVE: GUID = GUID::from_u128(0x05589f81_c356_11ce_bf01_00aa0055595a);
    fn kind(f: &mut [u8], tag: u16) -> DMO_MEDIA_TYPE {
        DMO_MEDIA_TYPE { majortype: AUDIO, subtype: GUID::from_values(tag as u32, 0, 0x10, [0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]), bFixedSizeSamples: true.into(), bTemporalCompression: false.into(), lSampleSize: u16::from_le_bytes([f[12], f[13]]) as u32, formattype: WAVE, pUnk: ManuallyDrop::new(None), cbFormat: f.len() as u32, pbFormat: f.as_mut_ptr() }
    }
    /// Разобрать xWMA декодером Windows Media.
    pub fn xwma(w: &sound::Wave) -> Result<Pcm> {
        ensure!(w.block > 0 && !w.data.is_empty(), t!("в файле нет сжатого звука"));
        let head = |tag: u16, avg: u32, block: u16, extra: &[u8]| -> Vec<u8> {
            [&tag.to_le_bytes()[..], &w.channels.to_le_bytes(), &w.rate.to_le_bytes(), &avg.to_le_bytes(), &block.to_le_bytes(), &16u16.to_le_bytes(), &(extra.len() as u16).to_le_bytes(), extra].concat()
        };
        // В .xwm нет настроек кодировщика; для него они постоянные: 31 (так же поступают FAudio и ffmpeg).
        let mut a = head(sound::XWMA, w.bytes_per_second, w.block, &[0, 0, 0, 0, 31, 0, 0, 0, 0, 0]);
        let mut b = head(1, w.rate * w.channels as u32 * 2, w.channels * 2, &[]);
        let mut data: Vec<u8> = vec![];
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let d: IMediaObject = CoCreateInstance(&WMA_DECODER, None, CLSCTX_INPROC_SERVER).context(t!("в Windows нет декодера Windows Media: в версиях N он ставится отдельно (Media Feature Pack)"))?;
            d.SetInputType(0, Some(&kind(&mut a, sound::XWMA)), 0).context(t!("декодер не принял звук"))?;
            d.SetOutputType(0, Some(&kind(&mut b, 1)), 0).context(t!("декодер не принял вид результата"))?;
            let pull = |data: &mut Vec<u8>| -> Result<()> {
                loop {
                    let m: IMediaBuffer = Mem { d: UnsafeCell::new(vec![0; 1 << 18]), n: Cell::new(0) }.into();
                    let mut o = [DMO_OUTPUT_DATA_BUFFER { pBuffer: ManuallyDrop::new(Some(m.clone())), ..Default::default() }];
                    let mut st = 0;
                    let r = d.ProcessOutput(0, &mut o, &mut st);
                    let more = o[0].dwStatus & DMO_OUTPUT_DATA_BUFFERF_INCOMPLETE.0 as u32 != 0;
                    ManuallyDrop::drop(&mut o[0].pBuffer);
                    r.context(t!("декодер остановился"))?;
                    let (mut p, mut n) = (std::ptr::null_mut(), 0);
                    m.GetBufferAndLength(Some(&mut p), Some(&mut n))?;
                    if n > 0 { data.extend(std::slice::from_raw_parts(p, n as usize)) }
                    if !more { return Ok(()) }
                }
            };
            // Кусками: так декодеру хватает места, а длинная музыка не требует двойной памяти.
            for c in w.data.chunks(w.block as usize * 16) {
                let m: IMediaBuffer = Mem { n: Cell::new(c.len() as u32), d: UnsafeCell::new(c.to_vec()) }.into();
                d.ProcessInput(0, &m, 0, 0, 0).context(t!("декодер не принял кусок"))?;
                pull(&mut data)?;
            }
            d.Discontinuity(0)?;
            pull(&mut data)?;
        }
        let mut data: Vec<i16> = data.chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]])).collect();
        // Настоящая длина записана в файле.
        if let Some(n) = w.decoded.last() { data.truncate(*n as usize / 2) }
        ensure!(!data.is_empty(), t!("декодер ничего не вернул"));
        Ok(Pcm { rate: w.rate, channels: w.channels, data })
    }
}

/// Не Windows: программа там нужна только для проверок, поэтому звук «играет» молча.
#[cfg(not(windows))]
mod dev {
    use super::*;
    use std::time::Instant;
    pub const RATE: u32 = 44100;
    pub fn speakers() -> u32 { 1 }
    pub struct Out(Instant, u32, f32);
    impl Out {
        pub fn open(p: &Pcm) -> Result<Out> { ensure!(!p.data.is_empty(), t!("звук пуст")); Ok(Out(Instant::now(), p.rate, p.seconds())) }
        pub fn at(&self) -> u64 { (self.0.elapsed().as_secs_f32().min(self.2) * self.1 as f32) as u64 }
        pub fn done(&self) -> bool { self.0.elapsed().as_secs_f32() >= self.2 }
    }
    pub struct In;
    impl In {
        pub fn open(_: Option<u32>) -> Result<In> { anyhow::bail!(t!("запись работает только в Windows")) }
        pub fn take(&mut self) -> Vec<i16> { vec![] }
        pub fn pause(&mut self) -> Result<()> { Ok(()) }
        pub fn finish(&mut self) -> Vec<i16> { vec![] }
    }
    pub fn microphones() -> Vec<String> { vec![] }
    pub fn xwma(_: &sound::Wave) -> Result<Pcm> { anyhow::bail!(t!("звук xWMA разбирается только в Windows")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_for_lips_is_plain() {
        assert_eq!(plain("“We’ve been looking…” — (sighs) for you."), "We've been looking... - for you.");
        assert_eq!(plain("- Щит, ёж и Юля"), "scht, yozh ee yoolya".replace("scht", "scheet"));
        assert_eq!(plain("<Alias=Player> hello [x"), "hello");
    }
    #[test]
    fn other_rate_keeps_length_and_pitch() {
        let p = Pcm { rate: 22050, channels: 1, data: (0..22050).map(|i| ((i as f32 * 0.1).sin() * 9000.0) as i16).collect() };
        let q = resample(&p, 44100);
        assert_eq!(q.data.len(), 44100);
        let cross = |p: &Pcm| p.data.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        assert!((cross(&p) as i32 - cross(&q) as i32).abs() <= 1);
    }
    #[test]
    fn plays_and_reports() {
        if cfg!(windows) { return }
        let a = Audio::new(|| {});
        let p = Pcm { rate: 8000, channels: 1, data: vec![100; 1200] };
        a.play("x", move || Ok(p));
        let t = std::time::Instant::now();
        while a.now().len == 0.0 && t.elapsed().as_secs() < 5 { std::thread::sleep(Duration::from_millis(5)) }
        assert_eq!(a.now().what.as_deref(), Some("x"));
        while a.now().what.is_some() && t.elapsed().as_secs() < 5 { std::thread::sleep(Duration::from_millis(5)) }
        assert!(a.now().what.is_none() && a.now().at > 0.1);
        a.play("нет", || anyhow::bail!("файла нет"));
        while a.now().error.is_none() && t.elapsed().as_secs() < 5 { std::thread::sleep(Duration::from_millis(5)) }
        assert_eq!(a.now().error.as_deref(), Some("файла нет"));
    }
}

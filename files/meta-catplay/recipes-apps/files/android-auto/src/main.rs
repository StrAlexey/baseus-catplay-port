// SPDX-License-Identifier: GPL-2.0-only
// aa_c2a: wireless Android Auto for the dongle. Separate from CarPlay: the two never run at the same time.
use std::collections::VecDeque;
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[repr(C)] struct IoVec { p: *mut u8, n: usize }
#[repr(C)] struct MsgHdr { name: usize, namelen: u32, iov: *mut IoVec, iovlen: i32, ctl: *mut u32, ctllen: u32, flags: i32 }
#[repr(C)] struct PollFd { fd: i32, ev: i16, rev: i16 }
unsafe extern "C" {
    fn recvmsg(fd: i32, m: *mut MsgHdr, flags: i32) -> isize;
    fn poll(p: *mut PollFd, n: u32, ms: i32) -> i32;
    fn mount(a: *const std::ffi::c_char, b: *const std::ffi::c_char, c: *const std::ffi::c_char, f: u32, d: usize) -> i32;
    fn fcntl(fd: i32, c: i32, a: i32) -> i32;
}
macro_rules! log { ($($a:tt)*) => { say(&format!("[aa {:.2}] {}\n", uptime(), format!($($a)*))) } }
/// The dongle loses power without warning, so every line goes to flash at once. Two files of 48 KiB at most
fn say(s: &str) {
    print!("{s}");
    let p = var("AA_LOG", "/persist/aa.log"); if !Path::new("/persist").exists() { return; }
    if fs::metadata(&p).is_ok_and(|m| m.len() > 48 << 10) { let _ = fs::rename(&p, format!("{p}.1")); }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&p) { let _ = f.write_all(s.as_bytes()); let _ = f.sync_data(); }
}
/// A switch: a file in /persist, or the same name built into the image
fn flag(n: &str) -> bool { Path::new(&format!("/persist/aa_{n}")).exists() || Path::new(&format!("/etc/android-auto/{n}")).exists() }
fn uptime() -> f64 { fs::read_to_string("/proc/uptime").ok().and_then(|s| s.split(' ').next()?.parse().ok()).unwrap_or(0.0) }
fn err(s: impl Into<String>) -> io::Error { io::Error::other(s.into()) }
fn var(k: &str, d: &str) -> String { std::env::var(k).unwrap_or_else(|_| d.into()) }
fn secs(k: &str, d: u64) -> Duration { Duration::from_secs(var(k, "").parse().unwrap_or(d)) }
fn ready(fd: i32, ms: i32) -> bool { let mut p = PollFd { fd, ev: 1, rev: 0 }; unsafe { poll(&mut p, 1, ms) > 0 } }

// ---------- D-Bus, only what BlueZ needs
#[derive(Debug, Clone)] enum V { S(String), N(u64), A(Vec<V>) }
impl V {
    fn s(&self) -> &str { if let V::S(s) = self { s } else { "" } }
    fn a(&self) -> &[V] { if let V::A(a) = self { a } else { &[] } }
    fn get(&self, k: &str) -> Option<&V> { self.a().iter().find(|e| e.a().first().is_some_and(|x| x.s() == k)).and_then(|e| e.a().get(1)) }
    fn yes(&self, k: &str) -> bool { matches!(self.get(k), Some(V::N(1))) }
}
struct Rd<'a> { b: &'a [u8], p: usize }
fn skip(s: &[u8], i: usize) -> usize {
    match s.get(i) {
        Some(b'a') => skip(s, i + 1),
        Some(b'(' | b'{') => { let mut j = i + 1; while j < s.len() && !matches!(s[j], b')' | b'}') { j = skip(s, j); } j + 1 }
        _ => i + 1,
    }
}
fn align_of(c: u8) -> usize { match c { b'y' | b'g' | b'v' => 1, b'n' | b'q' => 2, b'x' | b't' | b'd' | b'(' | b'{' => 8, _ => 4 } }
impl Rd<'_> {
    fn al(&mut self, n: usize) { self.p = self.p.next_multiple_of(n); }
    fn num(&mut self, n: usize) -> Option<u64> { self.al(n); let v = self.b.get(self.p..self.p + n)?; self.p += n; Some(v.iter().rev().fold(0, |a, x| a << 8 | *x as u64)) }
    fn text(&mut self, n: usize) -> Option<String> { let v = String::from_utf8_lossy(self.b.get(self.p..self.p.checked_add(n)?)?).into_owned(); self.p += n + 1; Some(v) }
    fn val(&mut self, s: &[u8], i: &mut usize, depth: u8) -> Option<V> {
        if depth > 16 { return None; }
        let c = *s.get(*i)?; *i += 1;
        Some(match c {
            b'y' => V::N(self.num(1)?), b'n' | b'q' => V::N(self.num(2)?), b'x' | b't' | b'd' => V::N(self.num(8)?),
            b's' | b'o' => { let n = self.num(4)? as usize; V::S(self.text(n)?) }
            b'g' => { let n = self.num(1)? as usize; V::S(self.text(n)?) }
            b'v' => { let n = self.num(1)? as usize; let g = self.text(n)?; self.val(g.as_bytes(), &mut 0, depth + 1)? }
            b'a' => { let n = self.num(4)? as usize; self.al(align_of(*s.get(*i)?)); let end = self.p.checked_add(n)?; let mut v = vec![];
                      if end > self.b.len() { return None; }
                      while self.p < end { let at = self.p; v.push(self.val(s, &mut i.clone(), depth + 1)?); if self.p == at { return None; } }
                      *i = skip(s, *i); V::A(v) }
            b'(' | b'{' => { self.al(8); let mut v = vec![]; while !matches!(s.get(*i)?, b')' | b'}') { v.push(self.val(s, i, depth + 1)?); } *i += 1; V::A(v) }
            _ => V::N(self.num(4)?),
        })
    }
}
#[derive(Default)] struct Wr(Vec<u8>);
impl Wr {
    fn al(&mut self, n: usize) { while self.0.len() % n != 0 { self.0.push(0); } }
    fn u(&mut self, v: u32) -> &mut Self { self.al(4); self.0.extend(v.to_le_bytes()); self }
    fn s(&mut self, s: &str) -> &mut Self { self.u(s.len() as u32); self.0.extend(s.as_bytes()); self.0.push(0); self }
    fn g(&mut self, s: &str) -> &mut Self { self.0.push(s.len() as u8); self.0.extend(s.as_bytes()); self.0.push(0); self }
    fn v(&mut self, v: &O) -> &mut Self { match v { O::S(s) => { self.g("s").s(s); } O::Q(q) => { self.g("q").al(2); self.0.extend(q.to_le_bytes()); } O::B(b) => { self.g("b").u(*b as u32); } O::U(b) => { self.g("u").u(*b); } } self }
}
enum O<'a> { S(&'a str), Q(u16), B(bool), U(u32) }
struct Msg { ty: u8, serial: u32, reply: u32, path: String, member: String, sender: String, error: String, body: Vec<V>, fds: Vec<OwnedFd> }
struct Bus { s: UnixStream, n: u32, acc: Vec<u8>, fds: VecDeque<OwnedFd>, q: VecDeque<Msg> }
const BZ: &str = "org.bluez";
impl Bus {
    fn open() -> io::Result<Bus> {
        let mut s = UnixStream::connect(var("AA_DBUS", "/run/dbus/system_bus_socket"))?;
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.write_all(b"\0AUTH EXTERNAL 30\r\nNEGOTIATE_UNIX_FD\r\nBEGIN\r\n")?;
        let (mut l, mut c) = (vec![], [0u8]);
        while l.iter().filter(|x| **x == b'\n').count() < 2 { s.read_exact(&mut c)?; l.push(c[0]); }
        let l = String::from_utf8_lossy(&l).into_owned();
        if !l.starts_with("OK ") || !l.contains("AGREE_UNIX_FD") { return Err(err(format!("bus said {l}"))); }
        let mut b = Bus { s, n: 0, acc: vec![], fds: VecDeque::new(), q: VecDeque::new() };
        b.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "Hello", "", &[])?;
        Ok(b)
    }
    fn send(&mut self, ty: u8, to: &str, path: &str, iface: &str, member: &str, reply: u32, sig: &str, body: &[u8]) -> io::Result<u32> {
        self.n += 1;
        let mut w = Wr(vec![b'l', ty, 0, 1]);
        w.u(body.len() as u32).u(self.n).u(0);
        for (k, t, v) in [(1u8, "o", path), (2, "s", iface), (3, "s", member), (4, "s", if ty == 3 { "org.bluez.Error.Rejected" } else { "" }), (6, "s", to)] { if !v.is_empty() { w.al(8); w.0.push(k); w.g(t).s(v); } }
        if reply != 0 { w.al(8); w.0.push(5); w.g("u").u(reply); }
        if !sig.is_empty() { w.al(8); w.0.push(8); w.g("g").g(sig); }
        let n = w.0.len() as u32 - 16; w.0[12..16].copy_from_slice(&n.to_le_bytes());
        w.al(8); w.0.extend(body);
        self.s.write_all(&w.0)?;
        Ok(self.n)
    }
    fn parse(&mut self) -> io::Result<Option<Msg>> {
        if self.acc.len() < 16 { return Ok(None); }
        let u = |i: usize| u32::from_le_bytes(self.acc[i..i + 4].try_into().unwrap()) as usize;
        if self.acc[0] != b'l' || u(4) > 1 << 24 || u(12) > 1 << 20 { return Err(err("bad bus message")); }
        let start = (16 + u(12)).next_multiple_of(8); let end = start + u(4);
        if self.acc.len() < end { return Ok(None); }
        let m: Vec<u8> = self.acc.drain(..end).collect();
        let mut o = Msg { ty: m[1], serial: u32::from_le_bytes(m[8..12].try_into().unwrap()), reply: 0, path: String::new(), member: String::new(), sender: String::new(), error: String::new(), body: vec![], fds: vec![] };
        let h = Rd { b: &m[..start], p: 12 }.val(b"a(yv)", &mut 0, 0).ok_or_else(|| err("bad bus header"))?;
        let mut sig = String::new();
        for f in h.a() { let (V::N(k), Some(v)) = (&f.a()[0], f.a().get(1)) else { continue };
            match (k, v) { (1, _) => o.path = v.s().into(), (3, _) => o.member = v.s().into(), (4, _) => o.error = v.s().into(), (7, _) => o.sender = v.s().into(), (8, _) => sig = v.s().into(),
                (5, V::N(n)) => o.reply = *n as u32, (9, V::N(n)) => for _ in 0..*n { o.fds.extend(self.fds.pop_front()); }, _ => {} } }
        let (mut r, mut i) = (Rd { b: &m[start..], p: 0 }, 0);
        while i < sig.len() { match r.val(sig.as_bytes(), &mut i, 0) { Some(v) => o.body.push(v), None => return Err(err("bad bus body")) } }
        Ok(Some(o))
    }
    fn next(&mut self, wait: Duration) -> io::Result<Option<Msg>> {
        let end = Instant::now() + wait;
        loop {
            if let Some(m) = self.parse()? { return Ok(Some(m)); }
            let ms = end.saturating_duration_since(Instant::now()).as_millis() as i32;
            if !ready(self.s.as_raw_fd(), ms) { return Ok(None); }
            let (mut b, mut c) = ([0u8; 4096], [0u32; 32]);
            let mut io_ = IoVec { p: b.as_mut_ptr(), n: b.len() };
            let mut h = MsgHdr { name: 0, namelen: 0, iov: &mut io_, iovlen: 1, ctl: c.as_mut_ptr(), ctllen: 128, flags: 0 };
            let n = unsafe { recvmsg(self.s.as_raw_fd(), &mut h, 0x40000000) }; // CLOEXEC
            if n <= 0 { return Err(err("bus closed")); }
            self.acc.extend(&b[..n as usize]);
            if h.ctllen >= 16 && c[1] == 1 && c[2] == 1 { for f in &c[3..(c[0] as usize / 4).min(32)] { self.fds.push_back(unsafe { OwnedFd::from_raw_fd(*f as i32) }); } }
        }
    }
    fn call(&mut self, to: &str, path: &str, iface: &str, member: &str, sig: &str, body: &[u8]) -> io::Result<Vec<V>> {
        let n = self.send(1, to, path, iface, member, 0, sig, body)?;
        let end = Instant::now() + Duration::from_secs(10);
        while let Some(m) = self.next(end.saturating_duration_since(Instant::now()))? {
            if m.reply == n { return if m.ty == 3 { Err(err(format!("{member}: {}", m.error))) } else { Ok(m.body) }; }
            self.q.push_back(m);
        }
        Err(err(format!("{member}: no answer")))
    }
    fn event(&mut self, wait: Duration) -> io::Result<Option<Msg>> { if let Some(m) = self.q.pop_front() { return Ok(Some(m)); } self.next(wait) }
    fn set(&mut self, path: &str, k: &str, v: O) -> io::Result<()> { let mut w = Wr::default(); w.s("org.bluez.Adapter1").s(k).v(&v); self.call(BZ, path, "org.freedesktop.DBus.Properties", "Set", "ssv", &w.0).map(|_| ()) }
    fn profile(&mut self, path: &str, uuid: &str, opt: &[(&str, O)]) -> io::Result<()> {
        let mut d = Wr::default(); for (k, v) in opt { d.al(8); d.s(k).v(v); }
        let mut w = Wr::default(); w.s(path).s(uuid).u(d.0.len() as u32).al(8); w.0.extend(d.0);
        self.call(BZ, "/org/bluez", "org.bluez.ProfileManager1", "RegisterProfile", "osa{sv}", &w.0).map(|_| ())
    }
}

// ---------- Bluetooth part
const AA: &str = "4de17a00-52cb-11e6-bdf4-0800200c9a66";
const HSP_HS: &str = "00001108-0000-1000-8000-00805f9b34fb";
const HSP_AG: &str = "00001112-0000-1000-8000-00805f9b34fb";
const IAP2: &str = "00000000-deca-fade-deca-deafdecacafe";
struct Radio { bus: Bus, adapter: String, own: bool, shown: bool, keep: Vec<OwnedFd>, said: String, paging: u32, next: Instant, turn: usize }
impl Radio {
    /// `own` = CarPlay is not running, so we answer pairing ourselves
    fn open(own: bool) -> io::Result<Radio> {
        let mut bus = Bus::open()?;
        let o = bus.call(BZ, "/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", "", &[])?;
        let adapter = o.first().and_then(|o| o.a().iter().find(|e| e.a().get(1).is_some_and(|i| i.get("org.bluez.Adapter1").is_some()))).map(|e| e.a()[0].s().to_string()).ok_or_else(|| err("no Bluetooth adapter"))?;
        if own {
            let mut w = Wr::default(); w.s("/aa/agent").s("NoInputNoOutput");
            bus.call(BZ, "/org/bluez", "org.bluez.AgentManager1", "RegisterAgent", "os", &w.0)?;
            let mut w = Wr::default(); w.s("/aa/agent");
            bus.call(BZ, "/org/bluez", "org.bluez.AgentManager1", "RequestDefaultAgent", "o", &w.0)?;
            for (k, v) in [("Powered", O::B(true)), ("DiscoverableTimeout", O::U(0)), ("PairableTimeout", O::U(0)), ("Pairable", O::B(true)), ("Discoverable", O::B(true))] { bus.set(&adapter, k, v)?; }
        }
        log!("Bluetooth ready on {adapter}, own={own}");
        let mut r = Radio { bus, adapter, own, shown: false, keep: vec![], said: String::new(), paging: 0, next: Instant::now() + if own { Duration::ZERO } else { secs("AA_CARPLAY_FIRST", 15) }, turn: 0 };
        if own { r.offer(true)?; }
        Ok(r)
    }
    /// Next to CarPlay nothing new is visible over Bluetooth while an iPhone is here
    fn offer(&mut self, on: bool) -> io::Result<()> {
        if self.shown == on { return Ok(()); }
        self.shown = on; log!("Android Auto over Bluetooth: {}", if on { "offered" } else { "hidden" });
        let bus = &mut self.bus;
        if !on { for p in ["/aa/wifi", "/aa/hsp"] { let mut w = Wr::default(); w.s(p); bus.call(BZ, "/org/bluez", "org.bluez.ProfileManager1", "UnregisterProfile", "o", &w.0)?; } return Ok(()); }
        bus.profile("/aa/wifi", AA, &[("Name", O::S("Android Auto Wireless")), ("Role", O::S("server")), ("Channel", O::Q(8)), ("RequireAuthentication", O::B(true)), ("RequireAuthorization", O::B(false))])?;
        bus.profile("/aa/hsp", HSP_HS, &[("Name", O::S("HSP HS")), ("Role", O::S("client"))])
    }
    /// Paired Android phones; None if an iPhone is connected right now (then we stay silent)
    fn phones(&mut self) -> io::Result<Option<Vec<String>>> {
        let o = self.bus.call(BZ, "/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", "", &[])?;
        let (mut v, iphone) = (vec![], var("AA_IPHONE_UUID", IAP2)); // the variable is only for the emulator
        for e in o.first().map(|o| o.a()).unwrap_or(&[]) {
            let (p, Some(d)) = (e.a()[0].s(), e.a().get(1).and_then(|i| i.get("org.bluez.Device1"))) else { continue };
            if !p.starts_with(&self.adapter) { continue; }
            let has = |u: &str| d.get("UUIDs").is_some_and(|l| l.a().iter().any(|x| x.s() == u));
            if has(&iphone) { if d.yes("Connected") { return Ok(None); } } else if d.yes("Paired") && has(HSP_AG) { v.push(p.to_string()); }
        }
        Ok(Some(v))
    }
    /// Serves BlueZ and calls phones; returns the Bluetooth socket of an Android phone that wants Android Auto
    fn step(&mut self, wait: Duration, page: bool) -> io::Result<Option<(String, OwnedFd)>> {
        if page && self.paging == 0 && Instant::now() >= self.next {
            self.next = Instant::now() + secs("AA_PAGE_EVERY", 8);
            match self.phones()? {
                None => self.offer(false)?,
                Some(l) => {
                    self.offer(true)?;
                    if !l.is_empty() {
                        let p = &l[self.turn % l.len()]; self.turn += 1; if self.said.is_empty() { log!("calling {p}"); }
                        let mut w = Wr::default(); w.s(HSP_AG);
                        self.paging = self.bus.send(1, BZ, p, "org.bluez.Device1", "ConnectProfile", 0, "s", &w.0)?;
                    }
                }
            }
        }
        let Some(mut m) = self.bus.event(wait)? else { return Ok(None) };
        if m.ty != 1 { if m.reply != 0 && m.reply == self.paging { self.paging = 0; if m.ty == 3 && self.said != m.error { log!("call result: {}, calling on", m.error); self.said = m.error; } } return Ok(None); }
        let ok = !matches!(m.member.as_str(), "RequestPinCode" | "RequestPasskey");
        self.bus.send(if ok { 2 } else { 3 }, &m.sender, "", "", "", m.serial, "", &[])?;
        if m.member == "Release" { return Ok(None); }
        if m.member != "Cancel" { log!("BlueZ: {} {}", m.path, m.member); }
        if m.member != "NewConnection" { return Ok(None); }
        let Some(fd) = m.fds.pop() else { return Ok(None) };
        if m.path == "/aa/wifi" { return Ok(Some((m.body[0].s().into(), fd))); }
        self.keep.clear(); self.keep.push(fd); Ok(None)
    }
}
// frames are [len u16 BE][id u16 BE][protobuf]
fn pb_str(o: &mut Vec<u8>, f: u8, s: &str) { o.push(f << 3 | 2); o.push(s.len() as u8); o.extend(s.as_bytes()); }
fn pb_int(o: &mut Vec<u8>, f: u8, mut v: u32) { o.push(f << 3); while v > 127 { o.push(v as u8 | 128); v >>= 7; } o.push(v as u8); }
fn put_frame(s: &mut impl Write, id: u16, b: &[u8]) -> io::Result<()> { let mut o = (b.len() as u16).to_be_bytes().to_vec(); o.extend(id.to_be_bytes()); o.extend(b); s.write_all(&o) }
struct Wifi { ip: String, ssid: String, key: String, bssid: String }
impl Wifi { fn load() -> io::Result<Wifi> {
    let c = fs::read_to_string(var("AA_HOSTAPD", "/etc/hostapd.conf"))?;
    let g = |k: &str| c.lines().rev().find_map(|l| l.trim().strip_prefix(k)?.strip_prefix('=').map(str::to_string)).ok_or_else(|| err(format!("no {k} in hostapd.conf")));
    Ok(Wifi { ip: var("AA_IP", "192.168.50.2"), ssid: g("ssid")?, key: g("wpa_passphrase")?, bssid: fs::read_to_string(var("AA_BSSID", "/sys/class/net/wlan0/address"))?.trim().to_uppercase() })
} }
fn hand_over(fd: OwnedFd, w: Wifi, gone: Arc<AtomicBool>) {
    unsafe { let f = fcntl(fd.as_raw_fd(), 3, 0); fcntl(fd.as_raw_fd(), 4, f & !0o4000); } // blocking
    let mut s = File::from(fd);
    let mut go = || -> io::Result<()> {
        let mut b = vec![]; pb_str(&mut b, 1, &w.ip); pb_int(&mut b, 2, 5288); put_frame(&mut s, 1, &b)?;
        loop {
            let mut h = [0u8; 4]; s.read_exact(&mut h)?;
            let mut b = vec![0; u16::from_be_bytes([h[0], h[1]]) as usize]; s.read_exact(&mut b)?;
            let id = h[3]; log!("phone says {id} ({} bytes)", b.len());
            if id == 2 { let mut b = vec![]; pb_str(&mut b, 1, &w.ssid); pb_str(&mut b, 2, &w.key); pb_str(&mut b, 3, &w.bssid); pb_int(&mut b, 4, 8); pb_int(&mut b, 5, 1); put_frame(&mut s, 3, &b)?; }
        }
    };
    let e = go(); gone.store(true, Ordering::Relaxed); log!("Bluetooth talk over: {}", e.unwrap_err());
}

// ---------- USB part
fn put(p: &str, v: &str) -> io::Result<()> { OpenOptions::new().write(true).open(p)?.write_all(v.as_bytes()) }
fn cfg(n: &str) -> String { format!("/sys/kernel/config/usb_gadget/{n}") }
pub fn descriptors(class: [u8; 3]) -> Vec<u8> {
    let set = |max: u16| { let mut d = vec![9, 4, 0, 0, 2, class[0], class[1], class[2], 1]; for a in [0x81u8, 0x02] { d.extend([7, 5, a, 2, max as u8, (max >> 8) as u8, 0]); } d };
    let mut o = vec![]; for v in [3u32, 0, 1 | 2 | 64 | 128, 3, 3] { o.extend(v.to_le_bytes()); }
    o.extend(set(64)); o.extend(set(512)); let n = o.len() as u32; o[4..8].copy_from_slice(&n.to_le_bytes()); o
}
struct Gadget { name: &'static str, ep0: File, udc: String }
impl Gadget {
    fn new(name: &'static str, pid: &str, class: [u8; 3], label: &str, udc: &str) -> io::Result<Gadget> {
        let (g, m) = (cfg(name), format!("/run/ffs-{name}"));
        for d in ["strings/0x409", "configs/c.1", &format!("functions/ffs.{name}")] { fs::create_dir_all(format!("{g}/{d}"))?; }
        for (k, v) in [("idVendor", "0x18d1"), ("idProduct", pid), ("strings/0x409/serialnumber", "CATPLAYAA0001"), ("strings/0x409/manufacturer", "Android"), ("strings/0x409/product", "Android"), ("configs/c.1/MaxPower", "500")] { put(&format!("{g}/{k}"), v)?; }
        let l = format!("{g}/configs/c.1/f"); if !Path::new(&l).exists() { std::os::unix::fs::symlink(format!("{g}/functions/ffs.{name}"), l)?; }
        fs::create_dir_all(&m)?;
        if !Path::new(&format!("{m}/ep0")).exists() { let c = |s: &str| CString::new(s).unwrap(); if unsafe { mount(c(name).as_ptr(), c(&m).as_ptr(), c("functionfs").as_ptr(), 0, 0) } != 0 { return Err(io::Error::last_os_error()); } }
        let mut ep0 = OpenOptions::new().read(true).write(true).open(format!("{m}/ep0"))?;
        ep0.write_all(&descriptors(class))?;
        let mut s = vec![]; for v in [2u32, (18 + label.len() + 1) as u32, 1, 1] { s.extend(v.to_le_bytes()); } s.extend([9, 4]); s.extend(label.as_bytes()); s.push(0);
        ep0.write_all(&s)?;
        put(&format!("{g}/UDC"), udc)?;
        Ok(Gadget { name, ep0, udc: udc.into() })
    }
    /// Waits for ENABLE, or for ACCESSORY_START when `start`
    fn wait(&mut self, start: bool, limit: Duration, alive: &dyn Fn() -> bool) -> io::Result<bool> {
        let end = Instant::now() + limit; let mut e = [0u8; 48];
        while Instant::now() < end && alive() {
            if !ready(self.ep0.as_raw_fd(), 200) { continue; }
            let n = self.ep0.read(&mut e)?;
            for e in e[..n].chunks_exact(12) {
                if e[8] == 4 && self.setup(&e[..8])? && start { return Ok(true); }
                if e[8] == 2 && !start { return Ok(true); }
            }
        }
        Ok(false)
    }
    fn setup(&mut self, s: &[u8]) -> io::Result<bool> {
        let n = u16::from_le_bytes([s[6], s[7]]) as usize; let mut b = vec![0u8; n]; let aoa = s[0] & 0x60 == 0x40;
        if s[0] & 0x80 != 0 {
            if aoa && s[1] == 51 && n >= 2 { b[0] = 2; let _ = self.ep0.write(&b); } else { let _ = self.ep0.read(&mut []); } // stall what we do not know
            return Ok(false);
        }
        let _ = self.ep0.read(&mut b);
        if aoa && s[1] == 52 { log!("car string {}: {}", s[4], String::from_utf8_lossy(&b).trim_end_matches('\0')); }
        Ok(aoa && s[1] == 53)
    }
}
fn unbind(name: &str) { let _ = put(&format!("{}/UDC", cfg(name)), "\n"); }
impl Drop for Gadget { fn drop(&mut self) { unbind(self.name); let _ = &self.udc; } }

/// Android Auto frame: [channel][flags][len u16 BE][total u32 BE if first of many]
fn to_car(mut from: impl Read, mut to: File, n: &AtomicU64) -> io::Result<()> {
    let mut b = vec![0u8; 8 + 65535];
    loop {
        from.read_exact(&mut b[..4])?;
        let mut l = 4 + u16::from_be_bytes([b[2], b[3]]) as usize; if b[1] & 3 == 1 { l += 4; }
        from.read_exact(&mut b[4..l])?;
        for c in b[..l].chunks(16384) { if to.write(c)? != c.len() { return Err(err("short USB write")); } }
        if l % 512 == 0 { let _ = to.write(&[])?; } // the end of a transfer must be a short packet, as on a real phone
        n.fetch_add(l as u64, Ordering::Relaxed);
    }
}
fn to_phone(mut from: File, mut to: impl Write, n: &AtomicU64) -> io::Result<()> {
    let mut b = vec![0u8; 16384];
    loop { let l = from.read(&mut b)?; to.write_all(&b[..l])?; n.fetch_add(l as u64, Ordering::Relaxed); }
}
fn udc() -> io::Result<String> { fs::read_dir("/sys/class/udc")?.flatten().next().map(|e| e.file_name().to_string_lossy().into_owned()).ok_or_else(|| err("no USB device controller")) }
/// Only the car can show how USB behaves after CarPlay, so keep what the kernel knows
fn usb_state(what: &str) {
    let g = |c: &str| fs::read_dir(format!("/sys/class/{c}")).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let f = |p: &Path, n: &str| fs::read_to_string(p.join(n)).unwrap_or_default().trim().to_string();
    let (u, r) = (g("udc"), g("usb_role"));
    log!("{what}; port: {}, speed: {}, role: {}", u.first().map(|p| f(p, "state")).unwrap_or_default(), u.first().map(|p| f(p, "current_speed")).unwrap_or_default(), r.first().map(|p| f(p, "role")).unwrap_or_default());
    static N: AtomicU64 = AtomicU64::new(0);
    if N.fetch_add(1, Ordering::Relaxed) < 3 && let Ok(o) = Command::new("dmesg").output() { for l in String::from_utf8_lossy(&o.stdout).lines().rev().filter(|l| l.contains("usb") || l.contains("musb") || l.contains("gadget")).take(8).collect::<Vec<_>>().iter().rev() { log!("  kernel: {l}"); } }
}
/// One ride with one phone: shows itself to the car as Android and relays until either side leaves
fn session(tcp: TcpStream) -> io::Result<()> {
    tcp.set_nodelay(true)?; tcp.set_nonblocking(false)?;
    let udc = udc()?;
    let peek = tcp.try_clone()?; // the phone may leave while the car is still thinking
    let alive = move || !(ready(peek.as_raw_fd(), 0) && matches!(peek.peek(&mut [0]), Ok(0) | Err(_)));
    let mut acc = loop {
        if !alive() { return Err(err("phone left before the car answered")); }
        let mut g = Gadget::new("aamtp", "0x4ee1", [6, 1, 1], "MTP", &udc)?;
        log!("shown to the car as an Android phone");
        if !g.wait(true, secs("AA_CAR_WAIT", 15), &alive)? { usb_state("the car did not ask for Android Auto"); continue; }
        std::thread::sleep(Duration::from_millis(20)); drop(g);
        std::thread::sleep(Duration::from_millis(var("AA_GAP_MS", "300").parse().unwrap_or(300)));
        let mut g = Gadget::new("aaacc", "0x2d00", [255, 255, 0], "Android Accessory Interface", &udc)?;
        if g.wait(false, Duration::from_secs(10), &alive)? { break g; }
        usb_state("the car did not open the accessory");
    };
    log!("accessory open, relaying");
    let (rd, wr) = (File::open("/run/ffs-aaacc/ep2")?, OpenOptions::new().write(true).open("/run/ffs-aaacc/ep1")?);
    let (up, down, over) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
    let spawn = |f: Box<dyn FnOnce() -> io::Result<()> + Send>, what: &'static str| { let o = over.clone(); std::thread::Builder::new().stack_size(65536).spawn(move || { let e = f(); log!("{what} ended: {}", e.unwrap_err()); o.store(true, Ordering::Relaxed); }) };
    let (t1, t2, d, u) = (tcp.try_clone()?, tcp.try_clone()?, down.clone(), up.clone());
    let a = spawn(Box::new(move || to_car(t1, wr, &d)), "phone to car")?;
    let b = spawn(Box::new(move || to_phone(rd, t2, &u)), "car to phone")?;
    while !over.load(Ordering::Relaxed) {
        if ready(acc.ep0.as_raw_fd(), 200) { let mut e = [0u8; 48]; let n = acc.ep0.read(&mut e)?;
            for e in e[..n].chunks_exact(12) { if e[8] == 4 { acc.setup(&e[..8])?; } if matches!(e[8], 1 | 3) { log!("the car closed the port"); over.store(true, Ordering::Relaxed); } } }
    }
    std::thread::sleep(Duration::from_millis(100));
    let _ = tcp.shutdown(std::net::Shutdown::Both); drop(acc);
    let _ = (a.join(), b.join());
    log!("ride over: {} bytes to the car, {} to the phone", down.load(Ordering::Relaxed), up.load(Ordering::Relaxed));
    Ok(())
}

// ---------- CarPlay on and off
fn sh(c: &str) -> bool { Command::new("/bin/sh").args(["-c", c]).status().is_ok_and(|s| s.success()) }
fn carplay(on: bool) {
    log!("CarPlay {}", if on { "on" } else { "off" });
    if on { sh("AA_INNER=1 /etc/init.d/catplay start"); return; }
    sh("AA_INNER=1 /etc/init.d/catplay stop; killall catplay_c2a; i=0; while pidof catplay_c2a && [ $i -lt 30 ]; do usleep 100000; i=$((i+1)); done; killall -9 catplay_c2a; for d in /sys/class/iphone/*/; do [ -e \"$d\" ] && basename $d > /sys/class/iphone/remove; done; for r in /sys/class/usb_role/*/role; do [ -e $r ] && echo device > $r; done; true");
    // the kernel cannot unload modules, so make sure the pretend iPhone has really let the port go
    if let Ok(f) = udc().and_then(|u| fs::read_to_string(format!("/sys/class/udc/{u}/function"))) && !f.trim().is_empty() { log!("USB is still held by {}", f.trim()); }
}
fn mode_file() -> String { var("AA_MODE_FILE", "/persist/aa_mode") }
/// Android Auto until no phone has shown up for a while
fn android(first: Option<(String, OwnedFd)>) -> io::Result<()> {
    if !Path::new("/sys/kernel/config/usb_gadget").exists() { sh("modprobe libcomposite; mount -t configfs none /sys/kernel/config"); }
    sh(&var("AA_FFS", "modprobe usb_f_fs"));
    let l = TcpListener::bind("0.0.0.0:5288")?; l.set_nonblocking(true)?;
    let mut r = Radio::open(true)?;
    let mut found = first; let gone = Arc::new(AtomicBool::new(true)); let busy = Arc::new(AtomicBool::new(false)); let mut seen = Instant::now(); let mut was = false;
    loop {
        if let Some((dev, fd)) = found.take() {
            log!("Android phone {dev}"); seen = Instant::now(); gone.store(false, Ordering::Relaxed);
            let (w, g) = (Wifi::load()?, gone.clone()); std::thread::Builder::new().stack_size(65536).spawn(move || hand_over(fd, w, g))?;
        }
        let b = busy.load(Ordering::Relaxed);
        if was && !b { seen = Instant::now(); } was = b;
        if !b { match l.accept() {
            Ok((t, a)) => { log!("phone is on Wi-Fi from {}", a.ip()); let _ = fs::write(mode_file(), "android"); busy.store(true, Ordering::Relaxed);
                let k = busy.clone(); std::thread::Builder::new().stack_size(131072).spawn(move || { if let Err(e) = session(t) { log!("ride failed: {e}"); } k.store(false, Ordering::Relaxed); })?; }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        } }
        if !b && seen.elapsed() > secs("AA_GIVE_UP", 40) { log!("no Android phone, back to CarPlay"); return Ok(()); }
        found = r.step(Duration::from_millis(200), !b && gone.load(Ordering::Relaxed))?;
    }
}
/// The car sees nothing until a phone is here: CarPlay looks for the USB port once a second and simply waits while it is not there
fn hide(on: bool) { log!("USB port {} CarPlay", if on { "hidden from" } else { "given to" }); sh(if on { "mount -t tmpfs aahide /sys/class/udc" } else { "while grep -q ^aahide /proc/mounts; do umount /sys/class/udc || break; done" }); }
/// CarPlay works, we only wait for an Android phone
fn watch(hidden: &mut bool) -> io::Result<(String, OwnedFd)> {
    let mut r = Radio::open(false)?; let t = Instant::now();
    loop {
        if *hidden { let iphone = r.phones()?.is_none();
            // no limit by default; AA_HIDE_MAX sets one in seconds
            if iphone || (std::env::var_os("AA_HIDE_MAX").is_some() && t.elapsed() > secs("AA_HIDE_MAX", 45)) { log!("{}", if iphone { "iPhone is here" } else { "nobody came, showing CarPlay anyway" }); hide(false); *hidden = false; if iphone { r.offer(false)?; } } }
        if let Some(f) = r.step(Duration::from_millis(if *hidden { 300 } else { 1000 }), true)? { return Ok(f); }
    }
}

fn main() -> io::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("usb") => { let l = TcpListener::bind("0.0.0.0:5288")?; loop { let r = session(l.accept()?.0); log!("{r:?}"); } }
        Some("run") => {}
        _ => { eprintln!("aa_c2a run | usb"); return Ok(()); }
    }
    log!("--- start, hide={}", flag("hide"));
    let mut on = false; // is CarPlay running
    let mut last = fs::read_to_string(mode_file()).is_ok_and(|m| m.trim() == "android");
    loop {
        let mut first = None;
        if !last {
            let mut hidden = flag("hide");
            if !on { if hidden { hide(true); } carplay(true); on = true; }
            loop { match watch(&mut hidden) { Ok(f) => { first = Some(f); break; } Err(e) => { log!("watching: {e}"); if hidden { hide(false); hidden = false; } std::thread::sleep(Duration::from_secs(5)); } } }
        }
        if on { carplay(false); on = false; }
        hide(false); // only now, so that CarPlay cannot grab the port in between
        if let Err(e) = android(first) { log!("Android Auto failed: {e}"); }
        unbind("aamtp"); unbind("aaacc"); let _ = fs::write(mode_file(), "carplay"); last = false;
    }
}

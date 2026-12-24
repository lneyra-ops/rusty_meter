use chrono::DateTime;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

use egui::{Color32, FontData, FontDefinitions, FontFamily};
use egui_dock::DockState;
use mio_serial::{SerialPortInfo, SerialStream};
use tokio::sync::{mpsc, oneshot};

use crate::multimeter::{GenScpi, MeterMode, RangeCmd, RateCmd, ScpiMode};
use crate::psu::{PsuEditMask, PsuLive, PsuModel, PsuUpdate};
use crate::scpi_macro::{
    BootstrapSettings, MacroTarget, MeterStatus, ScpiMacro, ScpiUiHint, SnapshotRange,
    bootstrap_commands, classify_idn, ensure_newline, idn_model, is_recordable_scpi,
    looks_like_idn, parse_macro_body, range_table_meter, snapshot_range, ui_hint_from_command,
};

// Submodules for split impl blocks
#[cfg(not(target_arch = "wasm32"))]
mod agent;
mod cal;
mod dib;
mod dib_graph;
mod graph;
#[cfg(not(target_arch = "wasm32"))]
mod hid;
pub mod history;
mod hotkeys;
pub mod job;
mod job_ui;
mod macros;
#[cfg(not(target_arch = "wasm32"))]
mod profile_ui;
mod rawlog;
mod recording;
mod report;
mod serial;
mod settings;
pub mod store;
mod stream;
mod ui;
#[cfg(not(target_arch = "wasm32"))]
mod victor_86bcd_capture_ui;
#[cfg(not(target_arch = "wasm32"))]
mod victor_readonly_serial;

/// How rusty_meter talks to the multimeter.
///
/// - `ScpiSerial` — SCPI over UART (OWON XDM series, remote control)
/// - `VictorHid` — **legacy** Victor 86B/C/D via USB HID + FS9922 cable (discontinued)
/// - `Victor86bcdSerial` — **newer** Victor (e.g. 86D): DM1107, opto-isolated CP2102 serial
/// - `Victor86eSerial` — Victor 86E via CP2102 UART + ES51932 ASCII frames (read only)
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ConnectionType {
    #[default]
    ScpiSerial,
    /// Legacy Victor 86B/C/D: USB HID, Fortune FS9922-DMM4. See `victor_fs9922` / sigrok wiki.
    #[cfg(not(target_arch = "wasm32"))]
    VictorHid,
    /// Newer Victor (e.g. 86D): DM1107, 9600 8N1 serial over opto-isolated USB. See `victor_dm1107`.
    #[cfg(not(target_arch = "wasm32"))]
    Victor86bcdSerial,
    /// Victor 86E: CP2102 serial 19200 7o1, Cyrustek ES51932. See `victor_es519xx` module.
    #[cfg(not(target_arch = "wasm32"))]
    Victor86eSerial,
}

/// Victor 86D / DM1107: 9600 baud, 8 data bits, no parity, 1 stop (8N1).
/// Line settings must be set on the builder before open — post-open `set_*` is unreliable.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_victor_8n1_serial(
    path: &str,
    baud: u32,
) -> Result<SerialStream, mio_serial::Error> {
    use mio_serial::{DataBits, Parity, SerialPortBuilderExt, StopBits};

    mio_serial::new(path, baud)
        .data_bits(DataBits::Eight)
        .parity(Parity::None)
        .stop_bits(StopBits::One)
        .open_native_async()
}

/// Victor 86E / ES51932: 19200 baud, 7 data bits, odd parity, 1 stop (7o1).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_victor_7o1_serial(
    path: &str,
    baud: u32,
) -> Result<SerialStream, mio_serial::Error> {
    use mio_serial::{DataBits, Parity, SerialPortBuilderExt, StopBits};

    mio_serial::new(path, baud)
        .data_bits(DataBits::Seven)
        .parity(Parity::Odd)
        .stop_bits(StopBits::One)
        .open_native_async()
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Beeper commands sent before giving up on a meter that ignores them.
const BEEP_TRIES: u8 = 3;

fn beep_scpi(on: bool) -> &'static str {
    if on {
        "SYST:BEEP:STATe ON\n"
    } else {
        "SYST:BEEP:STATe OFF\n"
    }
}

const MEM_DEPTH_DEFAULT: usize = 100; // Default slider value
const MEM_DEPTH_MAX_DEFAULT: usize = 2000; // Default maximum
const HIST_MEM_DEPTH_DEFAULT: usize = 1000; // Default histogram memory depth
const HIST_MEM_DEPTH_MAX_DEFAULT: usize = 10000; // Default maximum histogram memory depth

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum RecordingFormat {
    Csv,
    Json,
    Xlsx,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum RecordingMode {
    FixedInterval,
    Manual,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum TimestampFormat {
    Rfc3339,
    Unix,
}

/// One numeric quantity on a sample (DMM primary, PSU V/I/P, later a DMM secondary).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RecordChannel {
    pub name: String,
    pub unit: String,
    pub value: f64,
}

/// Named state on a sample (`output`, `mode`, fault bits, …).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RecordStatus {
    pub name: String,
    pub value: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Record {
    pub index: usize,
    #[serde(with = "chrono::serde::ts_seconds")]
    pub timestamp: DateTime<chrono::Utc>,
    pub channels: Vec<RecordChannel>,
    #[serde(default)]
    pub status: Vec<RecordStatus>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)] // a field added in an update must not reset every setting
struct ModeDisplaySettings {
    /// Show the same units and digits as the meter's own screen (they follow
    /// the range the meter is on: mV on the mV range, kΩ on the kΩ ranges).
    /// On by default; off = always plain V and Ω. (Saved under a new name so
    /// earlier defaults are not carried over.)
    #[serde(rename = "units_like_meter")]
    pub auto_scale_units: bool,
}

impl Default for ModeDisplaySettings {
    fn default() -> Self {
        Self {
            auto_scale_units: true,
        }
    }
}

/// We derive Deserialize/Serialize so we can persist app state on shutdown.
#[derive(Serialize, Deserialize)]
#[serde(default)] // if we add new fields, give them default values when deserializing old state
pub struct MyApp {
    connection_type: ConnectionType,
    serial_port: String,
    /// USB id of the meter last read on serial_port ("VID:PID:serial"), so the
    /// app can follow it when Windows gives it a new COM number.
    meter_usb_id: String,
    /// Profile list and when it was read (see cached_profiles).
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    profile_cache: Option<(std::time::Instant, Vec<crate::profile::ListedProfile>)>,
    /// Port name -> USB id, from the last port scan.
    #[serde(skip)]
    port_usb: Vec<(String, String)>,
    /// meter_usb_id already checked for this connection
    #[serde(skip)]
    usb_id_checked: bool,
    #[cfg(not(target_arch = "wasm32"))]
    hid_device_path: String,
    baud_rate: u32,
    bits: u32,
    stop_bits: u32,
    parity: bool,
    mem_depth: usize,              // Persistent, adjustable via slider
    mem_depth_max: usize,          // Persistent, maximum for slider
    hist_mem_depth: usize,         // Persistent, histogram memory depth
    hist_mem_depth_max: usize,     // Persistent, maximum for histogram memory depth
    hist_collect_interval_ms: u64, // Persistent, histogram collection interval
    hist_collect_active: bool,     // Persistent, whether histogram collection is active
    /// Old "Connect on startup" (no longer used; kept so old settings load).
    connect_on_startup: bool,
    /// Connect by itself: on start, and whenever the meter's port shows up
    /// again (plugged back in, switched on) – until Disconnect is pressed.
    auto_connect: bool,
    value_debug: bool,
    poll_interval_ms: u64,
    graph_update_interval_ms: u64, // Persistent, adjustable via slider in main GUI
    graph_update_interval_max: u64, // Persistent, maximum for graph update interval slider
    beeper_enabled: bool,          // Persistent, beeper state
    /// The app turned the meter's beeper off because it is in diode mode.
    #[serde(skip)]
    diode_muted: bool,
    /// The meter (its *IDN? answer) that was lost while muted in diode: its
    /// beeper is given back when that same meter reconnects.
    #[serde(skip)]
    beep_owed_idn: Option<String>,
    /// Beeper commands the meter has not taken yet (see `beeper_command`)
    #[serde(skip)]
    beep_tries: u8,
    /// Send *RST when disconnecting. Off by default: disconnecting must leave
    /// the meter exactly as it is. (New saved name, so the old default "on"
    /// is not carried over.)
    #[serde(rename = "reset_meter_on_disconnect")]
    rst_on_disconnect: bool,
    cont_threshold: u32, // Persistent continuity threshold (0-1000 ohms)
    diod_threshold: f32, // Persistent diode threshold (0-3.0 volts)
    /// Lock the meter's own keys while connected. Off by default: the meter
    /// stays usable from its front panel. (Saved under a new name so the old
    /// default "on" is not carried over.)
    #[serde(rename = "lock_meter_keys")]
    lock_remote: bool,
    #[serde(default)]
    psu_set_v: f32,
    #[serde(default)]
    psu_set_i: f32,
    #[serde(default)]
    psu_ovp: f32,
    #[serde(default)]
    psu_ocp: f32,
    curr_rate: usize,          // Persistent, current sampling rate index
    reverse_graph: bool,       // Persistent, whether to reverse graph direction
    graph_line_color: Color32, // Persistent, primary graph line (DMM / PSU voltage)
    #[serde(default = "default_graph_line_secondary")]
    graph_line_color_secondary: Color32, // PSU current
    #[serde(default = "default_graph_line_tertiary")]
    graph_line_color_tertiary: Color32, // PSU power
    hist_bar_color: Color32,   // Persistent, color for histogram bars
    measurement_font_color: Color32, // Persistent, color for measurement box font
    box_background_color: Color32, // Persistent, background color for measurement, mode, and option boxes
    #[serde(skip)]
    recording_open: bool, // Do not persist, whether recording viewport is open
    recording_format: RecordingFormat, // Persistent, selected recording format
    recording_file_path: String,   // Persistent, target file path
    recording_mode: RecordingMode, // Persistent, recording mode
    recording_interval_ms: u64,    // Persistent, fixed interval duration
    recording_active: bool,        // Persistent, whether recording is active
    recording_timestamp_format: TimestampFormat, // Persistent, timestamp format
    mode_display_settings: HashMap<MeterMode, ModeDisplaySettings>,
    #[serde(default)]
    scpi_macros: Vec<ScpiMacro>,
    #[serde(skip)]
    recording_data: Vec<Record>, // Do not persist recording data
    /// Rows already in the file (30 s background saves skip when unchanged)
    #[serde(skip)]
    recording_saved_len: usize,
    #[serde(skip)]
    recording_bg_busy: Arc<std::sync::atomic::AtomicBool>,
    #[serde(skip)]
    recording_bg_error: Arc<Mutex<Option<String>>>,
    #[serde(skip)]
    recording_data_len: usize, // Do not persist, tracks length of recording_data for auto-scroll
    #[serde(skip)]
    curr_meter: String,
    #[serde(skip)]
    metermode: MeterMode,
    #[serde(skip)]
    scpimode: ScpiMode,
    #[serde(skip)]
    confstring: String,
    #[serde(skip)]
    curr_meas: f64,
    #[serde(skip)]
    curr_unit: String,
    #[serde(skip)]
    portlist: VecDeque<String>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    hid_devicelist: VecDeque<(String, String)>,
    #[serde(skip)]
    values: VecDeque<f64>,
    #[serde(skip)]
    psu_curr_trace: VecDeque<f64>,
    #[serde(skip)]
    psu_power_trace: VecDeque<f64>,
    #[serde(skip)]
    hist_values: VecDeque<f64>, // Buffer for histogram data
    #[serde(skip)]
    serial: Option<SerialStream>,
    #[serde(skip)]
    device: Arc<Mutex<String>>, // Changed to shared ownership
    #[serde(skip)]
    ports: Vec<SerialPortInfo>,
    #[serde(skip)]
    tempdir: Option<tempfile::TempDir>,
    #[serde(skip)]
    settings_open: bool,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    agent_open: bool,
    #[serde(skip)]
    macros_open: bool,
    #[serde(skip)]
    selected_macro_id: Option<String>,
    #[serde(skip)]
    macro_recording: bool,
    #[serde(skip)]
    macro_record_buffer: String,
    #[serde(skip)]
    applied_idn: Option<String>,
    #[serde(skip)]
    poll_ready: Arc<AtomicBool>,
    #[serde(skip)]
    refresh_requested: Arc<AtomicBool>,
    #[serde(skip)]
    is_init: bool,
    #[serde(skip)]
    ratecmd: RateCmd,
    #[serde(skip)]
    rangecmd: Option<RangeCmd>,
    #[serde(skip)]
    curr_range: usize,
    #[serde(skip)]
    meter_auto_range: bool,
    #[serde(skip)]
    serial_rx: Option<mpsc::Receiver<Option<f64>>>, // handle measurements
    #[serde(skip)]
    serial_tx: Option<mpsc::Sender<String>>, // channel for sending commands to serial task
    #[serde(skip)]
    shutdown_tx: Option<oneshot::Sender<()>>, // Signal to shutdown serial task
    #[serde(skip)]
    /// Set on disconnect when diode had muted a beeper that was on: the
    /// serial task turns it back on before letting the meter go.
    restore_beep: Arc<std::sync::atomic::AtomicBool>,
    #[serde(skip)]
    mode_rx: Option<mpsc::Receiver<(MeterMode, String)>>, // Channel for mode + unit updates
    #[serde(skip)]
    status_rx: Option<mpsc::Receiver<MeterStatus>>,
    #[serde(skip)]
    psu_rx: Option<mpsc::Receiver<PsuUpdate>>,
    #[serde(skip)]
    scpi_is_psu: bool,
    #[serde(skip)]
    psu: PsuLive,
    #[serde(skip)]
    psu_model: PsuModel,
    #[serde(skip)]
    psu_edit: PsuEditMask,
    /// Graph limit lines / axis span; follows sliders and commits, not in-progress typing.
    #[serde(skip)]
    psu_plot_v: f32,
    #[serde(skip)]
    psu_plot_i: f32,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    victor_86bcd_rx: Option<mpsc::Receiver<crate::victor_dm1107::Dm1107LiveUpdate>>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    victor_lcd_display: String,
    #[serde(skip)]
    value_debug_shared: Arc<Mutex<bool>>, // Shared debug flag for live updates
    #[serde(skip)]
    poll_interval_shared: Arc<Mutex<u64>>, // Shared poll interval for live updates
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    victor_86bcd_capture_function: crate::victor_86bcd_capture::Victor86bcdCaptureFunction,
    #[cfg(not(target_arch = "wasm32"))]
    victor_86bcd_capture_unit: crate::victor_86bcd_capture::Victor86bcdCaptureUnit,
    #[cfg(not(target_arch = "wasm32"))]
    victor_86bcd_capture_dp_mode: crate::victor_86bcd_capture::Victor86bcdCaptureDpMode,
    #[cfg(not(target_arch = "wasm32"))]
    victor_86bcd_capture_digits: [crate::victor_86bcd_capture::LcdDigit; 4],
    #[cfg(not(target_arch = "wasm32"))]
    victor_86bcd_capture_dp_after: Option<u8>,
    #[cfg(not(target_arch = "wasm32"))]
    victor_86bcd_capture_notes: String,
    #[cfg(not(target_arch = "wasm32"))]
    victor_86bcd_capture_duration_ms: u64,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    victor_86bcd_capture_tx:
        Option<mpsc::Sender<crate::victor_86bcd_capture::Victor86bcdCaptureJob>>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    victor_86bcd_capture_status_shared:
        Arc<Mutex<crate::victor_86bcd_capture::Victor86bcdCaptureStatus>>,
    #[serde(skip)]
    last_graph_update: f64, // Track last graph update time
    #[serde(skip)]
    last_hist_collect_time: f64, // Track last histogram collection time
    #[serde(skip)]
    connection_state: ConnectionState, // New field to track connection status
    #[serde(skip)]
    connection_error: Option<String>, // New field to store connection error message
    /// connection_error holds our own "waiting for the meter" text
    #[serde(skip)]
    waiting_shown: bool,
    /// Commands waiting because the meter queue was full; sent in order.
    #[serde(skip)]
    cmd_backlog: VecDeque<String>,
    /// UI time (s) of the last reading from the meter. Used to stop showing
    /// and saving a frozen value when readings stop arriving.
    #[serde(skip)]
    last_sample_time: f64,
    /// Set when the meter task ended on its own (cable pulled / no reply).
    #[serde(skip)]
    meter_lost: bool,
    /// Disconnect was pressed (or the profile picker is open): no auto-connect
    /// until Connect is pressed again.
    #[serde(skip)]
    user_disconnected: bool,
    /// The range the meter says it is on (RANGE?, also in auto range), with the
    /// mode it was for: the big display uses its unit and decimals.
    #[serde(skip)]
    live_range: Option<(MeterMode, String)>,
    /// Last auto-connect try (UI time, s); tries run every 2 s.
    #[serde(skip)]
    auto_connect_last: f64,
    /// A reading arrived since the last connect: the meter really answers.
    #[serde(skip)]
    got_reading: bool,
    /// The meter was lost and auto-connect is waiting to bring it back.
    #[serde(skip)]
    reconnect_pending: bool,
    #[serde(skip)]
    last_record_time: f64, // Track last recording time for fixed interval
    graph_config: graph::GraphConfig, // Graph configuration
    /// Open job (work order, device), recording folder and on/off.
    #[serde(default)]
    job: job::JobSettings,
    #[serde(skip)]
    job_ui: job_ui::JobUi,
    #[serde(skip)]
    dib: dib::DibUi,
    #[serde(skip)]
    plot_dock_state: DockState<ui::PlotTab>, // Dock state for plot tabs
    /// Serve live readings on 127.0.0.1. Off until the user enables it.
    #[serde(default)]
    agent_listen: bool,
    /// Writes (mode, range, PSU, macros). Off until the user enables it,
    /// and off again after every restart (not saved), so control is never
    /// granted without the user asking in this session.
    #[serde(skip)]
    agent_control: bool,
    #[serde(default = "default_agent_port")]
    agent_port: u16,
    /// Stream panel for OBS (a read-only web page). Off until enabled.
    #[serde(default)]
    stream_on: bool,
    /// Also answer other computers on the network (else this PC only).
    #[serde(default)]
    stream_lan: bool,
    #[serde(default = "default_stream_port")]
    stream_port: u16,
    #[serde(skip)]
    stream_server: Option<stream::Server>,
    /// (port, network, reason) of a start that failed (shown in Settings).
    #[serde(skip)]
    stream_error: Option<(u16, bool, String)>,
    /// When the panel server was last stopped or failed to start.
    #[serde(skip)]
    stream_retry: Option<std::time::Instant>,
    #[serde(skip)]
    stream_snap: Arc<std::sync::RwLock<stream::Published>>,
    /// The last sample time the panel saw, and when (wall clock) it changed.
    #[serde(skip)]
    stream_seen_sample: f64,
    #[serde(skip)]
    stream_seen_at: Option<std::time::Instant>,
    /// Settings profile this window saves into. Empty while choosing one.
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(default = "default_profile_name")]
    profile_name: String,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    relaunch_profile: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    save_as_open: bool,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    save_as_name: String,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    save_as_error: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    manage_open: bool,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    delete_confirm: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    manage_error: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    profile_notice: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    agent_published: Option<Arc<RwLock<agent::Published>>>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    agent_cmd_tx: Option<std::sync::mpsc::Sender<agent::Pending>>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    agent_cmd_rx: Option<std::sync::mpsc::Receiver<agent::Pending>>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    agent_server: agent::AgentServer,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    agent_bind_error: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    agent_bind_failed_port: Option<u16>,
    #[cfg(not(target_arch = "wasm32"))]
    #[serde(skip)]
    agent_last_action: String,
}

fn default_graph_line_secondary() -> Color32 {
    Color32::from_rgb(255, 180, 40)
}

fn default_graph_line_tertiary() -> Color32 {
    Color32::from_rgb(80, 220, 120)
}

fn default_agent_port() -> u16 {
    crate::agent_proto::DEFAULT_PORT
}

fn default_stream_port() -> u16 {
    stream::DEFAULT_PORT
}

#[cfg(not(target_arch = "wasm32"))]
fn default_profile_name() -> String {
    crate::profile::DEFAULT_NAME.to_owned()
}

// Enum to track connection state
#[derive(PartialEq)]
enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
}

impl Default for MyApp {
    fn default() -> Self {
        Self {
            connection_type: ConnectionType::default(),
            serial_port: "".to_owned(),
            meter_usb_id: String::new(),
            #[cfg(not(target_arch = "wasm32"))]
            profile_cache: None,
            port_usb: Vec::new(),
            usb_id_checked: false,
            #[cfg(not(target_arch = "wasm32"))]
            hid_device_path: "".to_owned(),
            baud_rate: 115200,
            bits: 8,
            stop_bits: 1,
            parity: false,
            mem_depth: MEM_DEPTH_DEFAULT, // Default slider value: 100
            mem_depth_max: MEM_DEPTH_MAX_DEFAULT, // Default max: 2000
            hist_mem_depth: HIST_MEM_DEPTH_DEFAULT, // Default histogram memory depth: 1000
            hist_mem_depth_max: HIST_MEM_DEPTH_MAX_DEFAULT, // Default max: 10000
            hist_collect_interval_ms: 100, // Default to 100ms
            hist_collect_active: false,   // Default to stopped
            connect_on_startup: false,
            auto_connect: true,
            value_debug: false,
            curr_meter: "OWON XDM1041".to_owned(),
            metermode: MeterMode::Vdc,
            scpimode: ScpiMode::Idn,
            confstring: "".to_owned(),
            curr_meas: f64::NAN,
            curr_unit: "VDC".to_owned(),
            portlist: VecDeque::with_capacity(11),
            #[cfg(not(target_arch = "wasm32"))]
            hid_devicelist: VecDeque::with_capacity(4),
            values: VecDeque::with_capacity(MEM_DEPTH_DEFAULT + 1),
            psu_curr_trace: VecDeque::with_capacity(MEM_DEPTH_DEFAULT + 1),
            psu_power_trace: VecDeque::with_capacity(MEM_DEPTH_DEFAULT + 1),
            hist_values: VecDeque::with_capacity(MEM_DEPTH_DEFAULT + 1), // Initialize histogram buffer
            serial: None,
            device: Arc::new(Mutex::new("".to_owned())), // Initialize as shared
            ports: vec![],
            tempdir: tempfile::Builder::new().prefix("rustymeter").tempdir().ok(),
            settings_open: false,
            #[cfg(not(target_arch = "wasm32"))]
            agent_open: false,
            macros_open: false,
            selected_macro_id: None,
            macro_recording: false,
            macro_record_buffer: String::new(),
            applied_idn: None,
            poll_ready: Arc::new(AtomicBool::new(false)),
            refresh_requested: Arc::new(AtomicBool::new(false)),
            scpi_macros: vec![],
            is_init: false,
            ratecmd: RateCmd::default(),
            curr_rate: 0,
            rangecmd: Some(RangeCmd::default()),
            curr_range: 0,
            meter_auto_range: true,
            reverse_graph: false, // Default to right-to-left (most recent on right)
            graph_line_color: Color32::from_rgb(0, 255, 255), // Default to cyan (#00FFFF)
            graph_line_color_secondary: default_graph_line_secondary(),
            graph_line_color_tertiary: default_graph_line_tertiary(),
            hist_bar_color: Color32::from_rgb(0, 255, 255), // Default to cyan (#00FFFF)
            measurement_font_color: Color32::from_rgb(0, 255, 255), // Default to cyan (#00FFFF)
            box_background_color: Color32::from_rgba_unmultiplied(0, 0, 0, 255), // Default to black
            recording_open: false,                          // Always start closed
            recording_format: RecordingFormat::Xlsx,
            recording_file_path: "".to_owned(),
            recording_mode: RecordingMode::FixedInterval,
            recording_interval_ms: 1000, // Default to 1 second
            recording_active: false,
            recording_timestamp_format: TimestampFormat::Rfc3339, // Default to RFC3339
            recording_data: vec![],                               // Initialize empty, not persisted
            recording_saved_len: 0,
            recording_bg_busy: Default::default(),
            recording_bg_error: Default::default(),
            recording_data_len: 0, // Initialize to 0, tracks length of recording_data
            serial_rx: None,
            serial_tx: None,
            shutdown_tx: None, // Initially no shutdown signal
            restore_beep: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            mode_rx: None, // Initially no mode update channel
            status_rx: None,
            psu_rx: None,
            scpi_is_psu: false,
            psu: PsuLive::default(),
            psu_model: PsuModel::UNKNOWN,
            psu_edit: PsuEditMask::default(),
            psu_plot_v: 0.0,
            psu_plot_i: 0.0,
            #[cfg(not(target_arch = "wasm32"))]
            victor_86bcd_rx: None,
            #[cfg(not(target_arch = "wasm32"))]
            victor_lcd_display: String::new(),
            poll_interval_ms: 20,
            graph_update_interval_ms: 20, // Default to 20ms for ~50 FPS
            graph_update_interval_max: 1000, // Default maximum of 1000ms
            beeper_enabled: true,         // Default to on, per meter spec
            diode_muted: false,
            beep_tries: 0,
            beep_owed_idn: None,
            rst_on_disconnect: false, // leave the meter as it is
            cont_threshold: 50,       // Default continuity threshold: 50 ohms
            diod_threshold: 2.0,      // Default diode threshold: 2.0 volts (mid-range)
            lock_remote: false,       // meter keys stay usable
            psu_set_v: 0.0,
            psu_set_i: 0.0,
            psu_ovp: 0.0,
            psu_ocp: 0.0,
            value_debug_shared: Arc::new(Mutex::new(false)),
            poll_interval_shared: Arc::new(Mutex::new(20)),
            #[cfg(not(target_arch = "wasm32"))]
            victor_86bcd_capture_function:
                crate::victor_86bcd_capture::Victor86bcdCaptureFunction::default(),
            #[cfg(not(target_arch = "wasm32"))]
            victor_86bcd_capture_unit: crate::victor_86bcd_capture::Victor86bcdCaptureUnit::default(
            ),
            #[cfg(not(target_arch = "wasm32"))]
            victor_86bcd_capture_dp_mode:
                crate::victor_86bcd_capture::Victor86bcdCaptureDpMode::default(),
            #[cfg(not(target_arch = "wasm32"))]
            victor_86bcd_capture_digits: [crate::victor_86bcd_capture::LcdDigit::Off; 4],
            #[cfg(not(target_arch = "wasm32"))]
            victor_86bcd_capture_dp_after: None,
            #[cfg(not(target_arch = "wasm32"))]
            victor_86bcd_capture_notes: String::new(),
            #[cfg(not(target_arch = "wasm32"))]
            victor_86bcd_capture_duration_ms: 1000,
            #[cfg(not(target_arch = "wasm32"))]
            victor_86bcd_capture_tx: None,
            #[cfg(not(target_arch = "wasm32"))]
            victor_86bcd_capture_status_shared: Arc::new(Mutex::new(
                crate::victor_86bcd_capture::Victor86bcdCaptureStatus::default(),
            )),
            last_graph_update: 0.0,                          // Initialize to 0
            last_hist_collect_time: 0.0,                     // Initialize to 0
            connection_state: ConnectionState::Disconnected, // Initially disconnected
            connection_error: None,                          // No error initially
            waiting_shown: false,
            last_sample_time: 0.0,
            meter_lost: false,
            user_disconnected: false,
            auto_connect_last: -10.0,
            live_range: None,
            got_reading: false,
            reconnect_pending: false,
            cmd_backlog: VecDeque::new(),
            last_record_time: 0.0, // Initialize last recording time
            graph_config: graph::GraphConfig::default(), // Default graph config
            job: job::JobSettings::default(),
            job_ui: job_ui::JobUi::default(),
            dib: dib::DibUi::default(),
            plot_dock_state: DockState::new(vec![]), // Initialize empty, populated in update
            mode_display_settings: HashMap::default(),
            agent_listen: false,
            agent_control: false,
            agent_port: default_agent_port(),
            stream_on: false,
            stream_lan: false,
            stream_port: default_stream_port(),
            stream_server: None,
            stream_error: None,
            stream_retry: None,
            stream_snap: Arc::default(),
            stream_seen_sample: 0.0,
            stream_seen_at: None,
            #[cfg(not(target_arch = "wasm32"))]
            profile_name: default_profile_name(),
            #[cfg(not(target_arch = "wasm32"))]
            relaunch_profile: None,
            #[cfg(not(target_arch = "wasm32"))]
            save_as_open: false,
            #[cfg(not(target_arch = "wasm32"))]
            save_as_name: String::new(),
            #[cfg(not(target_arch = "wasm32"))]
            save_as_error: None,
            #[cfg(not(target_arch = "wasm32"))]
            manage_open: false,
            #[cfg(not(target_arch = "wasm32"))]
            delete_confirm: None,
            #[cfg(not(target_arch = "wasm32"))]
            manage_error: None,
            #[cfg(not(target_arch = "wasm32"))]
            profile_notice: None,
            #[cfg(not(target_arch = "wasm32"))]
            agent_published: None,
            #[cfg(not(target_arch = "wasm32"))]
            agent_cmd_tx: None,
            #[cfg(not(target_arch = "wasm32"))]
            agent_cmd_rx: None,
            #[cfg(not(target_arch = "wasm32"))]
            agent_server: agent::AgentServer::Idle,
            #[cfg(not(target_arch = "wasm32"))]
            agent_bind_error: None,
            #[cfg(not(target_arch = "wasm32"))]
            agent_bind_failed_port: None,
            #[cfg(not(target_arch = "wasm32"))]
            agent_last_action: String::new(),
        }
    }
}

/// A conflicting extra window copies Default's saved settings. It stays
/// disconnected; `apply_profile_startup` clears the profile name and the
/// connect-on-startup flag.
fn stored_or_default_profile(storage: Option<&dyn eframe::Storage>) -> MyApp {
    #[cfg(not(target_arch = "wasm32"))]
    if matches!(
        crate::profile::startup_profile(),
        Some(crate::profile::StartupView::Picker { .. })
    ) && let Some(text) = crate::profile::default_profile_app_ron()
        && let Ok(app) = ron::from_str::<MyApp>(&text)
    {
        return app;
    }
    storage
        .and_then(|storage| eframe::get_value(storage, eframe::APP_KEY))
        .unwrap_or_default()
}

impl MyApp {
    /// Called once before the first frame.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // This is also where you can customize the look and feel of egui using
        // `cc.egui_ctx.set_visuals` and `cc.egui_ctx.set_fonts`.
        let mut fonts = FontDefinitions::default();

        fonts.font_data.insert(
            "B612Mono-Bold".to_owned(),
            Arc::new(FontData::from_static(include_bytes!(
                "../../assets/fonts/B612Mono-Bold.ttf"
            ))),
        );

        let mut newfam = BTreeMap::new();
        newfam.insert(
            FontFamily::Name("B612Mono-Bold".into()),
            vec!["B612Mono-Bold".to_owned()],
        );
        fonts.families.append(&mut newfam);

        cc.egui_ctx.set_fonts(fonts);

        // Load previous app state (if any).
        // Note that you must enable the `persistence` feature for this to work.
        if let Some(storage) = cc.storage {
            let mut app = self::stored_or_default_profile(Some(storage));
            *app.value_debug_shared.lock().unwrap() = app.value_debug;
            *app.poll_interval_shared.lock().unwrap() = app.poll_interval_ms;
            app.poll_ready.store(false, Ordering::SeqCst);
            app.refresh_requested.store(false, Ordering::SeqCst);
            #[cfg(not(target_arch = "wasm32"))]
            app.ensure_agent_io();
            #[cfg(not(target_arch = "wasm32"))]
            app.apply_profile_startup(&cc.egui_ctx);
            app.clamp_loaded_limits();
            return app;
        }

        let mut app = stored_or_default_profile(None);
        #[cfg(not(target_arch = "wasm32"))]
        app.ensure_agent_io();
        #[cfg(not(target_arch = "wasm32"))]
        app.apply_profile_startup(&cc.egui_ctx);
        app.clamp_loaded_limits();
        *app.value_debug_shared.lock().unwrap() = app.value_debug;
        *app.poll_interval_shared.lock().unwrap() = app.poll_interval_ms;
        app
    }

    /// Saved numbers from an older version or a hand-edited file stay sane.
    fn clamp_loaded_limits(&mut self) {
        self.poll_interval_ms = self.poll_interval_ms.clamp(10, 10_000);
        self.mem_depth_max = self.mem_depth_max.clamp(10, 5_000_000);
        self.mem_depth = self.mem_depth.clamp(1, self.mem_depth_max);
        self.hist_mem_depth_max = self.hist_mem_depth_max.clamp(100, 5_000_000);
        self.hist_mem_depth = self.hist_mem_depth.clamp(1, self.hist_mem_depth_max);
        self.graph_config.max_bins = self.graph_config.max_bins.clamp(10, 10_000);
        self.graph_config.num_bins = self.graph_config.num_bins.min(self.graph_config.max_bins); // 0 = auto
        self.graph_update_interval_max = self.graph_update_interval_max.clamp(10, 60_000);
        self.graph_update_interval_ms = self
            .graph_update_interval_ms
            .clamp(1, self.graph_update_interval_max);
    }

    fn queue_scpi(&mut self, cmd: impl Into<String>, record: bool) {
        let cmd = ensure_newline(&cmd.into());
        if cmd.trim().is_empty() {
            return;
        }
        if record && self.macro_recording && is_recordable_scpi(&cmd) {
            self.macro_record_buffer.push_str(cmd.trim_end());
            self.macro_record_buffer.push('\n');
        }
        let Some(tx) = self.serial_tx.as_ref() else {
            return;
        };
        let value_debug = self.value_debug;
        // Keep order: once anything is waiting, new commands wait behind it.
        if !self.cmd_backlog.is_empty() {
            self.cmd_backlog.push_back(cmd);
            return;
        }
        match tx.try_send(cmd.clone()) {
            Ok(()) => {
                if value_debug {
                    println!("Command queued: {}", cmd.trim_end());
                }
            }
            Err(tokio::sync::mpsc::error::TrySendError::Full(pending)) => {
                self.cmd_backlog.push_back(pending);
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                if value_debug {
                    println!("Failed to queue command: serial task closed");
                }
            }
        }
    }

    fn run_macro_body(&mut self, body: &str, record: bool) {
        let parsed = parse_macro_body(body);
        if self.value_debug && !parsed.skipped_queries.is_empty() {
            println!("SCPI macro skipped queries: {:?}", parsed.skipped_queries);
        }
        for cmd in &parsed.commands {
            self.queue_scpi(cmd.clone(), record);
        }
        self.apply_scpi_hints(&parsed.commands);
        if self.scpi_is_psu {
            self.discard_stale_psu_status();
        }
        self.request_ui_refresh();
    }

    fn discard_stale_psu_status(&mut self) {
        let Some(rx) = self.psu_rx.as_mut() else {
            return;
        };
        let mut samples = Vec::new();
        while let Ok(update) = rx.try_recv() {
            if let PsuUpdate::Sample(sample) = update {
                samples.push(sample);
            }
        }
        for sample in samples {
            self.apply_psu_update(PsuUpdate::Sample(sample));
        }
    }

    fn apply_scpi_hints(&mut self, cmds: &[String]) {
        for cmd in cmds {
            if let Some(hint) = ui_hint_from_command(cmd) {
                self.apply_ui_hint(hint);
            }
        }
    }

    fn apply_ui_hint(&mut self, hint: ScpiUiHint) {
        match hint {
            ScpiUiHint::Mode { mode, range_param } => {
                self.adopt_mode(mode, None);
                if let Some(param) = range_param {
                    if let Some(idx) = self
                        .rangecmd
                        .as_ref()
                        .and_then(|r| r.index_of_param(&param))
                    {
                        self.curr_range = idx;
                        // In Temp, index 0 is the PT100 sensor, not auto-range.
                        self.meter_auto_range = idx == 0 && self.metermode != MeterMode::Temp;
                    }
                }
            }
            ScpiUiHint::Rate(code) => {
                if let Some(idx) = self.ratecmd.index_of_scpi(&code) {
                    self.curr_rate = idx;
                }
            }
            ScpiUiHint::Beep(on) => self.beeper_enabled = on,
            ScpiUiHint::ContThreshold(v) => self.cont_threshold = v,
            ScpiUiHint::DiodThreshold(v) => self.diod_threshold = v,
            ScpiUiHint::PsuOutput(on) => self.psu.output_on = on,
            ScpiUiHint::PsuVolt(v) => {
                self.psu.set_v = v;
                self.psu_plot_v = v;
            }
            ScpiUiHint::PsuCurr(i) => {
                self.psu.set_i = i;
                self.psu_plot_i = i;
            }
            ScpiUiHint::PsuOvp(v) => self.psu.ovp = v,
            ScpiUiHint::PsuOcp(i) => self.psu.ocp = i,
        }
    }

    /// The meter's beeper is one switch for continuity and diode. Diode must
    /// never beep, so the app turns it off while the meter is in diode and
    /// back on (if the Beeper box is ticked) when it leaves. `meter_beep` is
    /// what the meter just reported.
    fn beeper_policy(&mut self, meter_beep: Option<bool>) {
        let Some(on) = meter_beep else { return };
        if self.metermode == MeterMode::Diod {
            // Diode never beeps.
            if !self.diode_muted {
                // first report in diode: this is the meter's own setting,
                // remember it before muting (never restore a guess)
                self.beeper_enabled = on;
                self.diode_muted = true;
                self.beep_tries = 0;
            }
            if on {
                self.beeper_command(false);
            } else {
                self.beep_tries = 0; // muted: only failed tries count
            }
            return;
        }
        if self.diode_muted {
            // left diode: put the beeper back as it was, then trust the meter
            // again (continuity has its own rule below)
            let restore = self.metermode != MeterMode::Cont && self.beeper_enabled && !on;
            if restore && self.beeper_command(true) {
                return;
            }
            self.diode_muted = false;
        }
        self.beeper_enabled = on;
        if on {
            self.beep_tries = 0; // the meter took it: only failed tries count
        } else if self.metermode == MeterMode::Cont && self.beeper_command(true) {
            // Continuity always beeps (Luiggy, 23 Dec).
            self.beeper_enabled = true;
        }
    }

    /// Ask the meter to switch its beeper. A few tries, not forever, in case
    /// a meter ignores the command; `false` once the tries are used up.
    fn beeper_command(&mut self, on: bool) -> bool {
        if self.beep_tries >= BEEP_TRIES {
            return false;
        }
        self.beep_tries += 1;
        self.queue_scpi(beep_scpi(on), false);
        true
    }

    /// The Beeper box was clicked.
    pub(super) fn beeper_clicked(&mut self, on: bool) {
        self.beeper_enabled = on;
        self.beep_tries = 0; // a click is a fresh try
        if self.metermode == MeterMode::Diod {
            // diode stays silent: only remember what to give back afterwards
            self.diode_muted = true;
        } else {
            self.queue_scpi(beep_scpi(on), true);
        }
    }

    fn request_ui_refresh(&mut self) {
        self.refresh_requested.store(true, Ordering::SeqCst);
    }

    fn apply_range_raw(&mut self, raw: &str) {
        if raw.is_empty() {
            return;
        }
        if let Ok(n) = raw.parse::<usize>() {
            if n == 0 {
                self.curr_range = 0;
                return;
            }
            if self.rangecmd.as_ref().is_some_and(|r| n < r.len()) {
                self.curr_range = n;
                return;
            }
        }
        if let Some(idx) = self.rangecmd.as_ref().and_then(|r| r.index_of_param(raw)) {
            self.curr_range = idx;
        }
    }

    fn apply_meter_status(&mut self, status: MeterStatus) {
        if let Some(code) = status.rate
            && let Some(idx) = self.ratecmd.index_of_scpi(&code)
        {
            self.curr_rate = idx;
        }
        self.beeper_policy(status.beep);
        if let Some(raw) = status.range.as_deref().filter(|r| !r.trim().is_empty()) {
            self.live_range = Some((self.metermode, raw.to_owned()));
        }
        match snapshot_range(status.auto, status.range.as_deref()) {
            Some(SnapshotRange::Auto) => {
                self.meter_auto_range = true;
                self.curr_range = 0;
            }
            Some(SnapshotRange::Manual(raw)) => {
                self.meter_auto_range = false;
                self.apply_range_raw(&raw);
            }
            None => {}
        }
    }

    fn apply_psu_update(&mut self, update: PsuUpdate) {
        match update {
            PsuUpdate::Sample(sample) => {
                self.psu.apply_sample(sample);
                self.curr_meas = sample.volt;
                self.curr_unit = "V".to_owned();
                self.values.push_back(sample.volt);
                self.psu_curr_trace.push_back(sample.curr);
                self.psu_power_trace.push_back(sample.power);
                self.trim_graph_traces();
                #[cfg(not(target_arch = "wasm32"))]
                self.observe_live_sample();
            }
            PsuUpdate::Status(status) => {
                self.psu.apply_status(status, self.psu_edit);
                if !self.psu_edit.set_v {
                    self.psu_plot_v = self.psu.set_v;
                }
                if !self.psu_edit.set_i {
                    self.psu_plot_i = self.psu.set_i;
                }
            }
        }
    }

    fn trim_graph_traces(&mut self) {
        while self.values.len() > self.mem_depth {
            self.values.pop_front();
        }
        while self.psu_curr_trace.len() > self.mem_depth {
            self.psu_curr_trace.pop_front();
        }
        while self.psu_power_trace.len() > self.mem_depth {
            self.psu_power_trace.pop_front();
        }
    }

    fn bootstrap_settings(&self) -> BootstrapSettings {
        BootstrapSettings {
            rate_opt: self.ratecmd.get_opt(self.curr_rate).1.to_owned(),
            beeper_enabled: self.beeper_enabled,
            cont_threshold: self.cont_threshold,
            diod_threshold: self.diod_threshold,
            lock_remote: self.lock_remote,
            psu_set_v: self.psu.set_v,
            psu_set_i: self.psu.set_i,
            psu_ovp: self.psu.ovp,
            psu_ocp: self.psu.ocp,
        }
    }

    fn remember_psu_setpoints(&mut self) {
        self.psu_set_v = self.psu.set_v;
        self.psu_set_i = self.psu.set_i;
        self.psu_ovp = self.psu.ovp;
        self.psu_ocp = self.psu.ocp;
    }

    fn restore_psu_setpoints(&mut self) {
        let model = self.psu_model;
        self.psu.set_v = self.psu_set_v.clamp(0.0, model.v_max);
        self.psu.set_i = self.psu_set_i.clamp(0.0, model.i_max);
        self.psu.ovp = if self.psu_ovp > 0.0 {
            self.psu_ovp.clamp(0.0, model.ovp_max())
        } else {
            model.v_max
        };
        self.psu.ocp = if self.psu_ocp > 0.0 {
            self.psu_ocp.clamp(0.0, model.ocp_max())
        } else {
            model.i_max
        };
        self.psu.output_on = false;
        self.psu_plot_v = self.psu.set_v;
        self.psu_plot_i = self.psu.set_i;
    }

    fn apply_connect_sequence(&mut self, idn: &str) {
        if !looks_like_idn(idn) {
            return;
        }
        let family = classify_idn(idn);
        self.scpi_is_psu = family == crate::scpi_macro::ScpiFamily::SpePsu;
        #[cfg(not(target_arch = "wasm32"))]
        self.clear_agent_history();
        if self.scpi_is_psu {
            self.psu_model = crate::psu::model_from_idn(idn);
            self.psu = PsuLive::default();
            self.restore_psu_setpoints();
            self.values.clear();
            self.psu_curr_trace.clear();
            self.psu_power_trace.clear();
            #[cfg(not(target_arch = "wasm32"))]
            self.clear_agent_trace();
        }
        self.beep_tries = 0;
        // a restore is owed only to the very meter that was lost in diode
        self.diode_muted = self.beep_owed_idn.take().as_deref() == Some(idn);
        self.curr_meter = range_table_meter(idn);
        self.rangecmd = RangeCmd::new(&self.curr_meter, self.metermode);
        self.curr_range = 0;
        self.meter_auto_range = true;
        let bootstrap = bootstrap_commands(family, &self.bootstrap_settings());
        if self.value_debug {
            println!("IDN {idn:?} -> {family:?}, bootstrap: {bootstrap:?}");
        }
        for cmd in bootstrap {
            self.queue_scpi(cmd, false);
        }
        let matching: Vec<String> = self
            .scpi_macros
            .iter()
            .filter(|m| m.run_on_connect && m.applies_to.matches(idn))
            .map(|m| m.body.clone())
            .collect();
        for body in matching {
            let parsed = parse_macro_body(&body);
            for cmd in &parsed.commands {
                self.queue_scpi(cmd.clone(), false);
            }
            self.apply_scpi_hints(&parsed.commands);
        }
        if self.scpi_is_psu {
            self.discard_stale_psu_status();
        }
        self.request_ui_refresh();
        self.poll_ready.store(true, Ordering::SeqCst);
    }

    fn current_setup_scpi(&self) -> String {
        if self.scpi_is_psu {
            return [
                crate::psu::set_volt(self.psu.set_v),
                crate::psu::set_curr(self.psu.set_i),
                crate::psu::set_ovp(self.psu.ovp),
                crate::psu::set_ocp(self.psu.ocp),
                crate::psu::set_output(self.psu.output_on),
            ]
            .concat();
        }
        let mut lines = Vec::new();
        let conf = if let Some(rangecmd) = &self.rangecmd {
            rangecmd.gen_scpi(rangecmd.get_opt(self.curr_range).0)
        } else {
            self.metermode.default_conf().to_owned()
        };
        if !conf.trim().is_empty() {
            lines.push(conf);
        }
        lines.push(
            self.ratecmd
                .gen_scpi(self.ratecmd.get_opt(self.curr_rate).0),
        );
        if self.metermode == MeterMode::Cont || self.metermode == MeterMode::Diod {
            // diode: no beeper line, the app keeps it silent by itself and a
            // line here would overwrite what to give back afterwards
            if self.metermode != MeterMode::Diod {
                lines.push(beep_scpi(self.beeper_enabled).to_owned());
            }
            if self.metermode == MeterMode::Cont {
                lines.push(format!("CONT:THREshold {}\n", self.cont_threshold));
            } else {
                lines.push(format!("DIOD:THREshold {}\n", self.diod_threshold));
            }
        }
        lines.concat()
    }

    fn finish_macro_recording(&mut self) {
        self.macro_recording = false;
        let body = self.macro_record_buffer.trim().to_owned();
        self.macro_record_buffer.clear();
        if body.is_empty() {
            return;
        }
        let mut recorded = ScpiMacro::new("Recorded");
        recorded.body = if body.ends_with('\n') {
            body
        } else {
            format!("{body}\n")
        };
        recorded.applies_to = self.default_macro_target();
        recorded.show_as_button = true;
        recorded.run_on_connect = false;
        self.selected_macro_id = Some(recorded.id.clone());
        self.scpi_macros.push(recorded);
        self.macros_open = true;
    }

    fn default_macro_target(&self) -> MacroTarget {
        let idn = self.device.lock().unwrap().clone();
        let model = idn_model(&idn);
        if !model.is_empty() {
            MacroTarget::Model(model)
        } else {
            MacroTarget::OwonMeas
        }
    }

    fn adopt_mode(&mut self, mode: MeterMode, unit: Option<&str>) {
        if mode == self.metermode {
            if let Some(unit) = unit
                && unit != self.curr_unit
            {
                self.curr_unit = unit.to_owned();
            }
            return;
        }
        self.metermode = mode;
        self.beep_tries = 0;
        self.curr_unit = unit.unwrap_or(mode.default_unit()).to_owned();
        // the last reading and range belong to the old mode
        self.curr_meas = f64::NAN;
        self.live_range = None;
        self.values = VecDeque::new();
        self.psu_curr_trace = VecDeque::new();
        self.psu_power_trace = VecDeque::new();
        self.hist_values = VecDeque::new();
        self.rangecmd = if self.is_read_only() {
            None
        } else {
            RangeCmd::new(&self.curr_meter, mode)
        };
        self.curr_range = 0;
        self.meter_auto_range = true;
    }

    fn set_mode(&mut self, mode: MeterMode) {
        self.adopt_mode(mode, None);
        let cmd = mode.default_conf();
        self.confstring = cmd.to_owned();
        if !cmd.is_empty() {
            self.queue_scpi(cmd, true);
        }
        // Only the mode is sent, like pressing the mode key on the meter:
        // its beeper and thresholds stay as they are. Diode is the exception,
        // it must never beep (see beeper_policy).
        if mode == MeterMode::Diod
            && self.connection_state == ConnectionState::Connected
            && self.beeper_enabled
            && !self.diode_muted
        {
            self.diode_muted = true;
            self.beep_tries = 1;
            self.queue_scpi(beep_scpi(false), true);
        }
    }

    /// Auto-connect: is the remembered meter there to connect to? Re-reads
    /// the port list (a meter plugged in after start-up) and follows a meter
    /// that moved to another port.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn auto_connect_ready(&mut self) -> bool {
        if self.connection_type == ConnectionType::VictorHid {
            self.refresh_hid_devices();
            return !self.hid_device_path.is_empty()
                && self
                    .hid_devicelist
                    .iter()
                    .any(|(p, _)| p == &self.hid_device_path);
        }
        if self.serial_port.trim().is_empty() {
            return false; // no meter chosen yet: pick its port once in Settings
        }
        self.refresh_serial_ports();
        let mut here = self
            .portlist
            .iter()
            .any(|p| p.eq_ignore_ascii_case(self.serial_port.trim()));
        // Follow the meter by its USB id: also when its old COM number now
        // belongs to another device.
        if self.follow_moved_meter() {
            here = true;
        }
        // Keep a real "could not open" reason on screen; only replace our own
        // waiting text (or nothing).
        if !here
            && !self.reconnect_pending
            && (self.connection_error.is_none() || self.waiting_shown)
        {
            self.connection_error = Some(format!(
                "{} · {}",
                crate::trf!(
                    "Waiting for the meter on {} – plug it in or switch it on",
                    "Esperando el medidor en {} – conéctalo o enciéndelo",
                    self.serial_port.trim()
                ),
                self.ports_seen()
            ));
            self.waiting_shown = true;
        }
        here
    }

    /// "Windows sees: COM3, COM5" – the ports there are right now.
    pub(super) fn ports_seen(&self) -> String {
        if self.portlist.is_empty() {
            crate::brand::tr(
                "no COM ports found (USB driver missing?)",
                "no se encontró ningún puerto COM (¿falta el driver USB?)",
            )
            .to_owned()
        } else {
            let mut v: Vec<&str> = self.portlist.iter().map(|p| p.as_str()).collect();
            v.sort();
            crate::trf!("ports found: {}", "puertos encontrados: {}", v.join(", "))
        }
    }

    /// Plain reason when a serial port can't be opened.
    pub(super) fn open_error_text(&mut self, e: &mio_serial::Error) -> String {
        self.refresh_serial_ports();
        let port = self.serial_port.trim().to_owned();
        let text = e.to_string();
        let low = text.to_ascii_lowercase();
        // Windows reports both "in use" and "not there" as NoDevice, in the
        // PC's language, so decide by whether Windows lists the port.
        let listed = self.portlist.iter().any(|p| p.eq_ignore_ascii_case(&port));
        let in_use = low.contains("access is denied")
            || low.contains("permission denied")
            || low.contains("busy")
            || (listed && matches!(e.kind, mio_serial::ErrorKind::NoDevice));
        let reason = if in_use {
            crate::trf!(
                "{} is in use by another program (RailMeter, RSR Medidor or the OWON software) – close it and press Connect",
                "{} lo está usando otro programa (RailMeter, RSR Medidor o el software de OWON) – ciérralo y pulsa Conectar",
                port
            )
        } else if !listed {
            crate::trf!(
                "{} doesn't exist on this PC – pick the meter's port",
                "{} no existe en esta PC – elige el puerto del medidor",
                port
            )
        } else {
            crate::trf!("Failed to connect: {}", "No se pudo conectar: {}", text)
        };
        format!("{reason} · {}", self.ports_seen())
    }

    pub(super) fn refresh_serial_ports(&mut self) {
        self.portlist.clear();
        self.port_usb.clear();
        if let Ok(ports) = mio_serial::available_ports() {
            for p in ports {
                if let Some(id) = usb_id(&p.port_type) {
                    self.port_usb.push((p.port_name.clone(), id));
                }
                self.portlist.push_front(p.port_name);
            }
        }
    }

    /// Remember the USB id of the port the meter is reading on (once per connection).
    pub(super) fn remember_meter_usb(&mut self) {
        if self.usb_id_checked || self.connection_type != ConnectionType::ScpiSerial {
            return;
        }
        self.usb_id_checked = true;
        self.refresh_serial_ports();
        let port = self.serial_port.trim().to_owned();
        if let Some((_, id)) = self
            .port_usb
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(&port))
        {
            if *id != self.meter_usb_id {
                log::info!("meter USB id on {port}: {id}");
                self.meter_usb_id = id.clone();
            }
        }
    }

    /// The meter got a new COM number (other USB socket): switch to it.
    /// `true` when the port was changed. Ports must be refreshed first.
    pub(super) fn follow_moved_meter(&mut self) -> bool {
        let Some(new_port) = self.moved_meter_port() else {
            return false;
        };
        log::info!("meter moved {} -> {new_port}", self.serial_port.trim());
        self.dib.toast_pending = Some(crate::trf!(
            "Meter moved to {} – connecting there",
            "El medidor pasó a {} – conectando ahí",
            new_port
        ));
        self.serial_port = new_port;
        self.connection_error = None;
        self.waiting_shown = false;
        true
    }

    /// The remembered meter is on another port now: that port's name.
    pub(super) fn moved_meter_port(&self) -> Option<String> {
        if self.meter_usb_id.is_empty() {
            return None;
        }
        let same: Vec<&String> = self
            .port_usb
            .iter()
            .filter(|(_, id)| *id == self.meter_usb_id)
            .map(|(n, _)| n)
            .collect();
        // Without a serial number two meters would look the same: only follow
        // when exactly one port matches.
        if same.len() == 1 && !same[0].eq_ignore_ascii_case(self.serial_port.trim()) {
            Some(same[0].clone())
        } else {
            None
        }
    }

    /// Send waiting commands, in order, as room frees up in the meter queue.
    fn flush_cmd_backlog(&mut self) {
        let Some(tx) = self.serial_tx.as_ref() else {
            self.cmd_backlog.clear();
            return;
        };
        while let Some(cmd) = self.cmd_backlog.pop_front() {
            match tx.try_send(cmd) {
                Ok(()) => {}
                Err(tokio::sync::mpsc::error::TrySendError::Full(cmd)) => {
                    self.cmd_backlog.push_front(cmd);
                    break;
                }
                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                    self.cmd_backlog.clear();
                    break;
                }
            }
        }
    }

    // Method to handle disconnection
    fn disconnect(&mut self) {
        self.cmd_backlog.clear();
        self.live_range = None;
        // diode muted the meter's beeper: give it back before leaving, or
        // continuity stays silent after a disconnect in diode
        self.restore_beep
            .store(self.diode_muted && self.beeper_enabled, Ordering::SeqCst);
        self.diode_muted = false;
        self.beep_tries = 0;
        if let Some(shutdown_tx) = self.shutdown_tx.take() {
            let _ = shutdown_tx.send(()); // Signal the serial task to shut down
        }
        self.serial_tx = None; // Drop sender to stop sending commands
        self.serial_rx = None; // Drop receiver to stop receiving measurements
        self.mode_rx = None; // Drop mode receiver
        self.status_rx = None;
        self.psu_rx = None;
        if self.scpi_is_psu {
            self.remember_psu_setpoints();
        }
        self.scpi_is_psu = false;
        self.psu = PsuLive::default();
        self.psu_edit = PsuEditMask::default();
        self.psu_plot_v = 0.0;
        self.psu_plot_i = 0.0;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.victor_86bcd_rx = None;
            self.victor_lcd_display.clear();
            self.victor_86bcd_capture_tx = None;
        }
        self.serial = None; // Clear serial port
        self.connection_state = ConnectionState::Disconnected;
        self.connection_error = None; // Clear any previous error
        let mut device = self.device.lock().unwrap();
        *device = "".to_owned(); // Clear device string
        drop(device);
        self.applied_idn = None;
        self.poll_ready.store(false, Ordering::SeqCst);
        self.refresh_requested.store(false, Ordering::SeqCst);
        self.macro_recording = false;
        self.curr_meas = f64::NAN; // Reset measurement
        self.last_sample_time = 0.0;
        self.values.clear(); // Clear graph data
        self.dib.trace.clear(); // no line drawn across the time without a meter
        self.psu_curr_trace.clear();
        self.psu_power_trace.clear();
        self.hist_values.clear(); // Clear histogram data
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.clear_agent_trace();
            self.clear_agent_history();
        }
    }

    pub fn auto_scale_units(&self, mode: &MeterMode) -> bool {
        self.mode_display_settings
            .get(mode)
            .is_none_or(|s| s.auto_scale_units) // default = like the meter
    }

    pub fn set_auto_scale_units(&mut self, mode: MeterMode, enabled: bool) {
        self.mode_display_settings
            .entry(mode)
            .or_default()
            .auto_scale_units = enabled;
        // Optional: self.save_settings() if you have an immediate-save helper
    }

    pub fn is_read_only(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            matches!(
                self.connection_type,
                ConnectionType::VictorHid
                    | ConnectionType::Victor86bcdSerial
                    | ConnectionType::Victor86eSerial
            )
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn is_victor_connection(&self) -> bool {
        matches!(
            self.connection_type,
            ConnectionType::VictorHid
                | ConnectionType::Victor86bcdSerial
                | ConnectionType::Victor86eSerial
        )
    }

    /// Whether a mode button should appear in the control panel for the current connection.
    pub fn mode_visible_in_ui(&self, mode: MeterMode) -> bool {
        match mode {
            MeterMode::Fres => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.connection_type == ConnectionType::ScpiSerial
                        && crate::scpi_macro::supports_fres(&self.device.lock().unwrap())
                }
                #[cfg(target_arch = "wasm32")]
                {
                    false
                }
            }
            MeterMode::Duty => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.is_victor_connection()
                }
                #[cfg(target_arch = "wasm32")]
                {
                    false
                }
            }
            MeterMode::Per => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.connection_type == ConnectionType::ScpiSerial
                }
                #[cfg(target_arch = "wasm32")]
                {
                    true
                }
            }
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_sequence_refreshes_range_table_for_detected_meter() {
        let mut app = MyApp::default();
        assert_eq!(app.rangecmd.as_ref().unwrap().get_opt(1).0, "50mV");

        app.apply_connect_sequence("OWON,XDM1051,serial,V1.0");

        assert_eq!(app.curr_meter, "OWON XDM1051");
        assert_eq!(app.rangecmd.as_ref().unwrap().get_opt(1).0, "100mV");
        assert_eq!(app.curr_range, 0);
        assert!(app.meter_auto_range);
    }
}

/// "VID:PID:serial" for a USB serial port, None for other ports.
#[cfg(not(target_arch = "wasm32"))]
fn usb_id(t: &mio_serial::SerialPortType) -> Option<String> {
    match t {
        mio_serial::SerialPortType::UsbPort(u) => Some(format!(
            "{:04X}:{:04X}:{}",
            u.vid,
            u.pid,
            u.serial_number.as_deref().unwrap_or("")
        )),
        _ => None,
    }
}

#[cfg(test)]
mod usb_follow_tests {
    use super::*;

    fn app() -> MyApp {
        MyApp::default()
    }

    #[test]
    fn diode_never_beeps_and_continuity_gets_it_back() {
        let mut a = app();
        a.beeper_enabled = false; // stale app value: must not matter
        a.metermode = MeterMode::Diod;
        a.beeper_policy(Some(true)); // meter's beeper is on when diode starts
        assert!(
            a.diode_muted && a.beeper_enabled,
            "remembered from the meter"
        );
        a.beeper_policy(Some(false)); // muted now
        assert!(a.beeper_enabled);
        a.metermode = MeterMode::Cont;
        a.beeper_policy(Some(false)); // still off: app asks for ON
        assert!(!a.diode_muted && a.beeper_enabled && a.beep_tries == 1);
        a.beeper_policy(Some(true)); // back on
        assert!(!a.diode_muted && a.beeper_enabled);
        a.beeper_policy(Some(false)); // switched off on the meter: continuity turns it on again
        assert!(a.beeper_enabled);
        assert_eq!(a.beep_tries, 1);
    }

    #[test]
    fn disconnect_in_diode_gives_the_beeper_back() {
        let mut a = app();
        a.metermode = MeterMode::Diod;
        a.beeper_policy(Some(true)); // beeper was on, diode mutes it
        a.disconnect();
        assert!(
            a.restore_beep.load(Ordering::SeqCst),
            "ON is sent on the way out"
        );
        assert!(!a.diode_muted);
        // beeper was off before diode: nothing to give back
        let mut b = app();
        b.metermode = MeterMode::Diod;
        b.beeper_policy(Some(false));
        b.disconnect();
        assert!(!b.restore_beep.load(Ordering::SeqCst));
    }

    /// The beeper commands the app sent.
    fn sent(rx: &mut tokio::sync::mpsc::Receiver<String>) -> Vec<String> {
        let mut v = Vec::new();
        while let Ok(c) = rx.try_recv() {
            if c.contains("BEEP") {
                v.push(c.trim().to_owned());
            }
        }
        v
    }

    #[test]
    fn beeper_commands_diode_off_continuity_on_limited() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        let mut a = app();
        a.serial_tx = Some(tx);
        a.metermode = MeterMode::Diod;
        a.beeper_policy(Some(true)); // beeper on when diode starts
        assert_eq!(sent(&mut rx), ["SYST:BEEP:STATe OFF"], "diode mutes it");
        for _ in 0..5 {
            a.beeper_policy(Some(false));
        }
        assert!(sent(&mut rx).is_empty(), "diode: never ON");
        // to continuity with a meter that ignores ON: at most 3, not every poll
        a.adopt_mode(MeterMode::Cont, None);
        for _ in 0..10 {
            a.beeper_policy(Some(false));
        }
        assert_eq!(sent(&mut rx).len(), 3);
        // reconnect: tries again
        a.disconnect();
        let (tx2, rx2) = tokio::sync::mpsc::channel(64);
        rx = rx2;
        a.serial_tx = Some(tx2);
        a.metermode = MeterMode::Cont;
        a.beeper_policy(Some(false));
        assert_eq!(sent(&mut rx), ["SYST:BEEP:STATe ON"]);
        // the meter took it, later switched off again: turned on again
        a.beeper_policy(Some(true));
        for _ in 0..3 {
            a.beeper_policy(Some(false));
            a.beeper_policy(Some(true));
        }
        a.beeper_policy(Some(false));
        assert_eq!(sent(&mut rx).len(), 4, "only failed tries count");
    }

    #[test]
    fn diode_keeps_muting_when_turned_on_at_the_meter() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        let mut a = app();
        a.serial_tx = Some(tx);
        a.metermode = MeterMode::Diod;
        for _ in 0..6 {
            a.beeper_policy(Some(true)); // turned on at the meter's keys
            a.beeper_policy(Some(false)); // the app muted it again
        }
        assert_eq!(sent(&mut rx).len(), 6, "muted every time, not 3 times");
    }

    #[test]
    fn beeper_box_in_diode_sends_nothing() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        let mut a = app();
        a.serial_tx = Some(tx);
        a.metermode = MeterMode::Diod;
        a.beeper_policy(Some(false));
        a.beeper_clicked(true); // "beep again after diode"
        assert!(sent(&mut rx).is_empty(), "diode stays silent");
        a.adopt_mode(MeterMode::Vdc, None);
        a.beeper_policy(Some(false));
        assert_eq!(
            sent(&mut rx),
            ["SYST:BEEP:STATe ON"],
            "given back after diode"
        );
        // a meter that ignores it: a few tries, then the meter's state is taken
        for _ in 0..10 {
            a.beeper_policy(Some(false));
        }
        assert_eq!(sent(&mut rx).len(), 2);
        assert!(!a.diode_muted && !a.beeper_enabled);
        // outside diode a click is sent right away
        a.beeper_clicked(true);
        assert_eq!(sent(&mut rx), ["SYST:BEEP:STATe ON"]);
    }

    #[test]
    fn beeper_is_owed_only_to_the_meter_that_was_lost() {
        const A: &str = "OWON,XDM1051,111,V3";
        const B: &str = "OWON,XDM1051,222,V3";
        let lost = || {
            let mut a = app();
            a.beeper_enabled = true;
            a.beep_owed_idn = Some(A.to_owned()); // lost while muted in diode
            a
        };
        let mut a = lost();
        a.apply_connect_sequence(A);
        assert!(
            a.diode_muted && a.beep_owed_idn.is_none(),
            "same meter: owed"
        );
        let mut b = lost();
        b.apply_connect_sequence(B);
        assert!(!b.diode_muted, "another meter: its beeper is left alone");
        // picking Diode before a meter is connected must not guess a mute
        let mut c = app();
        c.beeper_enabled = true;
        c.set_mode(MeterMode::Diod);
        assert!(!c.diode_muted);
    }

    #[test]
    fn continuity_always_beeps() {
        let mut a = app();
        a.metermode = MeterMode::Diod; // connected with the meter in diode
        a.beeper_policy(Some(false)); // meter: beeper off (left muted earlier)
        assert!(!a.beeper_enabled, "diode stays silent");
        a.adopt_mode(MeterMode::Cont, None);
        a.beeper_policy(Some(false)); // still off: ON is sent right away
        assert!(a.beeper_enabled, "continuity turns it on");
        assert_eq!(a.beep_tries, 1);
        for _ in 0..5 {
            a.beeper_policy(Some(false)); // a meter that ignores it
        }
        assert_eq!(a.beep_tries, 3, "a few tries, not forever");
        // other modes leave the beeper as the meter has it
        let mut b = app();
        b.metermode = MeterMode::Vdc;
        b.beeper_policy(Some(false));
        assert!(!b.beeper_enabled && b.beep_tries == 0);
    }

    #[test]
    fn follows_meter_to_new_port() {
        let mut a = app();
        a.serial_port = "COM4".into();
        a.meter_usb_id = "1A86:7523:ABC".into();
        a.port_usb = vec![
            ("COM3".into(), "0403:6001:XYZ".into()),
            ("COM5".into(), "1A86:7523:ABC".into()),
        ];
        assert_eq!(a.moved_meter_port().as_deref(), Some("COM5"));
        // old COM4 now belongs to another device: still follow the meter
        a.port_usb.push(("COM4".into(), "067B:2303:".into()));
        assert_eq!(a.moved_meter_port().as_deref(), Some("COM5"));
    }

    #[test]
    fn no_follow_when_unknown_or_ambiguous() {
        let mut a = app();
        a.serial_port = "COM4".into();
        a.port_usb = vec![("COM5".into(), "1A86:7523:".into())];
        assert_eq!(a.moved_meter_port(), None, "nothing remembered yet");
        a.meter_usb_id = "1A86:7523:".into();
        a.port_usb.push(("COM6".into(), "1A86:7523:".into()));
        assert_eq!(a.moved_meter_port(), None, "two look-alike ports");
        a.port_usb.pop();
        assert_eq!(a.moved_meter_port().as_deref(), Some("COM5"));
        a.serial_port = "com5".into();
        assert_eq!(a.moved_meter_port(), None, "already on it");
    }
}

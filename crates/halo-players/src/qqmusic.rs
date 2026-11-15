//! QQ 音乐适配器（spec §5 / §11）。
//!
//! 来源：reports/spec_players.md §5（TXGuiFoundation 窗口、"artist - title" 标题、
//! UIA 0.9 s 刷新 / 2.5 s 宽限 / 连续 6 次失败、时钟标签配对、QRC 魔数 / XOR / 自定义 DES）
//! 与 §11；原版 players/qqmusic.py（_QRC_*、_clock_ms、_playback_clock_pair、QqMusicPlayer）。
//!
//! QRC 的 DES 不是标准实现（S 盒与置换表都和教科书 DES 不同），
//! 因此这里是按公开实现逐表移植的只解密版本；测试用已知答案向量校验。
//! 控制走 GSMTC：不发全局按键，也不点击别人的窗口。

use crate::base::{PlaybackStatus, PlayerAdapter, PlayerSnapshot, TrackInfo};
use crate::qrc_cache::QrcCache;
use crate::support;
use crate::throttle::{monotonic_clock, ClockFn, PollThrottle};
use crate::tracker::StatusTracker;

/// 进程名（原版 _PROCESS_KEYS）。
pub const PROCESS_NAME: &str = "qqmusic.exe";
/// QQ 音乐在 GSMTC 里的 AUMID（本机实测：`SourceAppUserModelId() == "QQMusic.exe"`）。
///
/// 有了它就不必再用「当前会话」——实测那会借到浏览器里的 B 站会话。
pub const AUMID: &str = "QQMusic.exe";
/// 主窗口类名（原版 players/exclusive.py::PLAYER_WINDOW_CLASSES）。
pub const WINDOW_CLASS: &str = "TXGuiFoundation";
/// 轮询间隔（spec §11：QQ 音乐 0.9 s）。
pub const POLL_INTERVAL_SECONDS: f64 = 0.9;
/// UIA 连续失败多少次后放弃（原版 _QQ_MAX_CONSECUTIVE_UIA_FAILURES）。
pub const MAX_CONSECUTIVE_FAILURES: u32 = 6;
/// 失败宽限期（原版 _QQ_FAILURE_GRACE_SECONDS）。
pub const FAILURE_GRACE_SECONDS: f64 = 2.5;
/// 静止多久判定暂停（spec §2.7 的 0.9 s）。
pub const QUIET_SECONDS: f64 = 0.9;

/// QRC 密文的魔数（原版 _QRC_MAGIC）：真实文件的前 11 字节，第 12 字节已经是密文。
pub const QRC_MAGIC: [u8; 11] = [
    0x98, 0x25, 0xB0, 0xAC, 0xE3, 0x02, 0x83, 0x68, 0xE8, 0xFC, 0x6C,
];

/// QRC 解密错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrcError {
    Empty,
    Misaligned,
    InflateFailed,
    NotUtf8,
}

impl QrcError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "QRC 加密数据为空",
            Self::Misaligned => "QRC 加密数据长度无效",
            Self::InflateFailed => "QRC 解压失败",
            Self::NotUtf8 => "QRC 歌词不是合法 UTF-8",
        }
    }
}

/// QRC 歌词解密：去魔数 → 每 8 字节分组 3DES 解密（尾块补零）→ zlib → UTF-8。
pub mod qrc {
    const QRC_KEY: &[u8; 24] = b"!@#)(*$%123ZXC!@!@#)(NHL";

    /// XOR 密钥（128 字节，照原版 `_QRC_XOR_KEY`）；对去掉魔数后的整个正文循环异或。
    const XOR_KEY: [u8; 128] = [
        0x62, 0x9F, 0x5B, 0x09, 0x00, 0xC3, 0x5E, 0x95, 0x23, 0x9F, 0x13, 0x11, 0x7E, 0xD8, 0x92,
        0x3F, 0xBC, 0x90, 0xBB, 0x74, 0x0E, 0xC3, 0x47, 0x74, 0x3D, 0x90, 0xAA, 0x3F, 0x51, 0xD8,
        0xF4, 0x11, 0x84, 0x9F, 0xDE, 0x95, 0x1D, 0xC3, 0xC6, 0x09, 0xD5, 0x9F, 0xFA, 0x66, 0xF9,
        0xD8, 0xF0, 0xF7, 0xA0, 0x90, 0xA1, 0xD6, 0xF3, 0xC3, 0xF3, 0xD6, 0xA1, 0x90, 0xA0, 0xF7,
        0xF0, 0xD8, 0xF9, 0x66, 0xFA, 0x9F, 0xD5, 0x09, 0xC6, 0xC3, 0x1D, 0x95, 0xDE, 0x9F, 0x84,
        0x11, 0xF4, 0xD8, 0x51, 0x3F, 0xAA, 0x90, 0x3D, 0x74, 0x47, 0xC3, 0x0E, 0x74, 0xBB, 0x90,
        0xBC, 0x3F, 0x92, 0xD8, 0x7E, 0x11, 0x13, 0x9F, 0x23, 0x95, 0x5E, 0xC3, 0x00, 0x09, 0x5B,
        0x9F, 0x62, 0x66, 0xA1, 0xD8, 0x52, 0xF7, 0x67, 0x90, 0xCA, 0xD6, 0x4A, 0xC3, 0x4A, 0xD6,
        0xCA, 0x90, 0x67, 0xF7, 0x52, 0xD8, 0xA1, 0x66,
    ];

    const SBOX: [[u8; 64]; 8] = [
        [
            14, 4, 13, 1, 2, 15, 11, 8, 3, 10, 6, 12, 5, 9, 0, 7, 0, 15, 7, 4, 14, 2, 13, 1, 10, 6,
            12, 11, 9, 5, 3, 8, 4, 1, 14, 8, 13, 6, 2, 11, 15, 12, 9, 7, 3, 10, 5, 0, 15, 12, 8, 2,
            4, 9, 1, 7, 5, 11, 3, 14, 10, 0, 6, 13,
        ],
        [
            15, 1, 8, 14, 6, 11, 3, 4, 9, 7, 2, 13, 12, 0, 5, 10, 3, 13, 4, 7, 15, 2, 8, 15, 12, 0,
            1, 10, 6, 9, 11, 5, 0, 14, 7, 11, 10, 4, 13, 1, 5, 8, 12, 6, 9, 3, 2, 15, 13, 8, 10, 1,
            3, 15, 4, 2, 11, 6, 7, 12, 0, 5, 14, 9,
        ],
        [
            10, 0, 9, 14, 6, 3, 15, 5, 1, 13, 12, 7, 11, 4, 2, 8, 13, 7, 0, 9, 3, 4, 6, 10, 2, 8,
            5, 14, 12, 11, 15, 1, 13, 6, 4, 9, 8, 15, 3, 0, 11, 1, 2, 12, 5, 10, 14, 7, 1, 10, 13,
            0, 6, 9, 8, 7, 4, 15, 14, 3, 11, 5, 2, 12,
        ],
        [
            7, 13, 14, 3, 0, 6, 9, 10, 1, 2, 8, 5, 11, 12, 4, 15, 13, 8, 11, 5, 6, 15, 0, 3, 4, 7,
            2, 12, 1, 10, 14, 9, 10, 6, 9, 0, 12, 11, 7, 13, 15, 1, 3, 14, 5, 2, 8, 4, 3, 15, 0, 6,
            10, 10, 13, 8, 9, 4, 5, 11, 12, 7, 2, 14,
        ],
        [
            2, 12, 4, 1, 7, 10, 11, 6, 8, 5, 3, 15, 13, 0, 14, 9, 14, 11, 2, 12, 4, 7, 13, 1, 5, 0,
            15, 10, 3, 9, 8, 6, 4, 2, 1, 11, 10, 13, 7, 8, 15, 9, 12, 5, 6, 3, 0, 14, 11, 8, 12, 7,
            1, 14, 2, 13, 6, 15, 0, 9, 10, 4, 5, 3,
        ],
        [
            12, 1, 10, 15, 9, 2, 6, 8, 0, 13, 3, 4, 14, 7, 5, 11, 10, 15, 4, 2, 7, 12, 9, 5, 6, 1,
            13, 14, 0, 11, 3, 8, 9, 14, 15, 5, 2, 8, 12, 3, 7, 0, 4, 10, 1, 13, 11, 6, 4, 3, 2, 12,
            9, 5, 15, 10, 11, 14, 1, 7, 6, 0, 8, 13,
        ],
        [
            4, 11, 2, 14, 15, 0, 8, 13, 3, 12, 9, 7, 5, 10, 6, 1, 13, 0, 11, 7, 4, 9, 1, 10, 14, 3,
            5, 12, 2, 15, 8, 6, 1, 4, 11, 13, 12, 3, 7, 14, 10, 15, 6, 8, 0, 5, 9, 2, 6, 11, 13, 8,
            1, 4, 10, 7, 9, 5, 0, 15, 14, 2, 3, 12,
        ],
        [
            13, 2, 8, 4, 6, 15, 11, 1, 10, 9, 3, 14, 5, 0, 12, 7, 1, 15, 13, 8, 10, 3, 7, 4, 12, 5,
            6, 11, 0, 14, 9, 2, 7, 11, 4, 1, 9, 12, 14, 2, 0, 6, 10, 13, 15, 3, 5, 8, 2, 1, 14, 7,
            4, 10, 8, 13, 15, 12, 9, 0, 3, 5, 6, 11,
        ],
    ];

    const KEY_RND_SHIFT: [u32; 16] = [1, 1, 2, 2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 1];
    const KEY_PERM_C: [usize; 28] = [
        56, 48, 40, 32, 24, 16, 8, 0, 57, 49, 41, 33, 25, 17, 9, 1, 58, 50, 42, 34, 26, 18, 10, 2,
        59, 51, 43, 35,
    ];
    const KEY_PERM_D: [usize; 28] = [
        62, 54, 46, 38, 30, 22, 14, 6, 61, 53, 45, 37, 29, 21, 13, 5, 60, 52, 44, 36, 28, 20, 12,
        4, 27, 19, 11, 3,
    ];
    const KEY_COMPRESSION: [usize; 48] = [
        13, 16, 10, 23, 0, 4, 2, 27, 14, 5, 20, 9, 22, 18, 11, 3, 25, 7, 15, 6, 26, 19, 12, 1, 40,
        51, 30, 36, 46, 54, 29, 39, 50, 44, 32, 47, 43, 48, 38, 55, 33, 52, 45, 41, 49, 35, 28, 31,
    ];

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Encrypt,
        Decrypt,
    }

    fn bitnum(a: &[u8], b: usize, c: usize) -> u32 {
        let byte = (b / 32) * 4 + 3 - (b % 32) / 8;
        (((a[byte] >> (7 - (b % 8))) & 0x01) as u32) << c
    }

    fn bitnum_intr(a: u32, b: usize, c: usize) -> u8 {
        (((a >> (31 - b)) & 0x0000_0001) << c) as u8
    }

    fn bitnum_intl(a: u32, b: usize, c: usize) -> u32 {
        ((a << b) & 0x8000_0000) >> c
    }

    fn sbox_bit(a: u8) -> usize {
        ((a & 0x20) | ((a & 0x1f) >> 1) | ((a & 0x01) << 4)) as usize
    }

    fn initial_permutation(input: &[u8]) -> (u32, u32) {
        let s0 = bitnum(input, 57, 31)
            | bitnum(input, 49, 30)
            | bitnum(input, 41, 29)
            | bitnum(input, 33, 28)
            | bitnum(input, 25, 27)
            | bitnum(input, 17, 26)
            | bitnum(input, 9, 25)
            | bitnum(input, 1, 24)
            | bitnum(input, 59, 23)
            | bitnum(input, 51, 22)
            | bitnum(input, 43, 21)
            | bitnum(input, 35, 20)
            | bitnum(input, 27, 19)
            | bitnum(input, 19, 18)
            | bitnum(input, 11, 17)
            | bitnum(input, 3, 16)
            | bitnum(input, 61, 15)
            | bitnum(input, 53, 14)
            | bitnum(input, 45, 13)
            | bitnum(input, 37, 12)
            | bitnum(input, 29, 11)
            | bitnum(input, 21, 10)
            | bitnum(input, 13, 9)
            | bitnum(input, 5, 8)
            | bitnum(input, 63, 7)
            | bitnum(input, 55, 6)
            | bitnum(input, 47, 5)
            | bitnum(input, 39, 4)
            | bitnum(input, 31, 3)
            | bitnum(input, 23, 2)
            | bitnum(input, 15, 1)
            | bitnum(input, 7, 0);

        let s1 = bitnum(input, 56, 31)
            | bitnum(input, 48, 30)
            | bitnum(input, 40, 29)
            | bitnum(input, 32, 28)
            | bitnum(input, 24, 27)
            | bitnum(input, 16, 26)
            | bitnum(input, 8, 25)
            | bitnum(input, 0, 24)
            | bitnum(input, 58, 23)
            | bitnum(input, 50, 22)
            | bitnum(input, 42, 21)
            | bitnum(input, 34, 20)
            | bitnum(input, 26, 19)
            | bitnum(input, 18, 18)
            | bitnum(input, 10, 17)
            | bitnum(input, 2, 16)
            | bitnum(input, 60, 15)
            | bitnum(input, 52, 14)
            | bitnum(input, 44, 13)
            | bitnum(input, 36, 12)
            | bitnum(input, 28, 11)
            | bitnum(input, 20, 10)
            | bitnum(input, 12, 9)
            | bitnum(input, 4, 8)
            | bitnum(input, 62, 7)
            | bitnum(input, 54, 6)
            | bitnum(input, 46, 5)
            | bitnum(input, 38, 4)
            | bitnum(input, 30, 3)
            | bitnum(input, 22, 2)
            | bitnum(input, 14, 1)
            | bitnum(input, 6, 0);

        (s0, s1)
    }

    fn inverse_permutation(s0: u32, s1: u32) -> [u8; 8] {
        let mut data = [0u8; 8];
        data[3] = bitnum_intr(s1, 7, 7)
            | bitnum_intr(s0, 7, 6)
            | bitnum_intr(s1, 15, 5)
            | bitnum_intr(s0, 15, 4)
            | bitnum_intr(s1, 23, 3)
            | bitnum_intr(s0, 23, 2)
            | bitnum_intr(s1, 31, 1)
            | bitnum_intr(s0, 31, 0);
        data[2] = bitnum_intr(s1, 6, 7)
            | bitnum_intr(s0, 6, 6)
            | bitnum_intr(s1, 14, 5)
            | bitnum_intr(s0, 14, 4)
            | bitnum_intr(s1, 22, 3)
            | bitnum_intr(s0, 22, 2)
            | bitnum_intr(s1, 30, 1)
            | bitnum_intr(s0, 30, 0);
        data[1] = bitnum_intr(s1, 5, 7)
            | bitnum_intr(s0, 5, 6)
            | bitnum_intr(s1, 13, 5)
            | bitnum_intr(s0, 13, 4)
            | bitnum_intr(s1, 21, 3)
            | bitnum_intr(s0, 21, 2)
            | bitnum_intr(s1, 29, 1)
            | bitnum_intr(s0, 29, 0);
        data[0] = bitnum_intr(s1, 4, 7)
            | bitnum_intr(s0, 4, 6)
            | bitnum_intr(s1, 12, 5)
            | bitnum_intr(s0, 12, 4)
            | bitnum_intr(s1, 20, 3)
            | bitnum_intr(s0, 20, 2)
            | bitnum_intr(s1, 28, 1)
            | bitnum_intr(s0, 28, 0);
        data[7] = bitnum_intr(s1, 3, 7)
            | bitnum_intr(s0, 3, 6)
            | bitnum_intr(s1, 11, 5)
            | bitnum_intr(s0, 11, 4)
            | bitnum_intr(s1, 19, 3)
            | bitnum_intr(s0, 19, 2)
            | bitnum_intr(s1, 27, 1)
            | bitnum_intr(s0, 27, 0);
        data[6] = bitnum_intr(s1, 2, 7)
            | bitnum_intr(s0, 2, 6)
            | bitnum_intr(s1, 10, 5)
            | bitnum_intr(s0, 10, 4)
            | bitnum_intr(s1, 18, 3)
            | bitnum_intr(s0, 18, 2)
            | bitnum_intr(s1, 26, 1)
            | bitnum_intr(s0, 26, 0);
        data[5] = bitnum_intr(s1, 1, 7)
            | bitnum_intr(s0, 1, 6)
            | bitnum_intr(s1, 9, 5)
            | bitnum_intr(s0, 9, 4)
            | bitnum_intr(s1, 17, 3)
            | bitnum_intr(s0, 17, 2)
            | bitnum_intr(s1, 25, 1)
            | bitnum_intr(s0, 25, 0);
        data[4] = bitnum_intr(s1, 0, 7)
            | bitnum_intr(s0, 0, 6)
            | bitnum_intr(s1, 8, 5)
            | bitnum_intr(s0, 8, 4)
            | bitnum_intr(s1, 16, 3)
            | bitnum_intr(s0, 16, 2)
            | bitnum_intr(s1, 24, 1)
            | bitnum_intr(s0, 24, 0);
        data
    }

    fn des_f(state: u32, key: &[u8]) -> u32 {
        let t1 = bitnum_intl(state, 31, 0)
            | ((state & 0xf000_0000) >> 1)
            | bitnum_intl(state, 4, 5)
            | bitnum_intl(state, 3, 6)
            | ((state & 0x0f00_0000) >> 3)
            | bitnum_intl(state, 8, 11)
            | bitnum_intl(state, 7, 12)
            | ((state & 0x00f0_0000) >> 5)
            | bitnum_intl(state, 12, 17)
            | bitnum_intl(state, 11, 18)
            | ((state & 0x000f_0000) >> 7)
            | bitnum_intl(state, 16, 23);

        let t2 = bitnum_intl(state, 15, 0)
            | ((state & 0x0000_f000) << 15)
            | bitnum_intl(state, 20, 5)
            | bitnum_intl(state, 19, 6)
            | ((state & 0x0000_0f00) << 13)
            | bitnum_intl(state, 24, 11)
            | bitnum_intl(state, 23, 12)
            | ((state & 0x0000_00f0) << 11)
            | bitnum_intl(state, 28, 17)
            | bitnum_intl(state, 27, 18)
            | ((state & 0x0000_000f) << 9)
            | bitnum_intl(state, 0, 23);

        let lrgstate = [
            ((t1 >> 24) & 0xff) as u8 ^ key[0],
            ((t1 >> 16) & 0xff) as u8 ^ key[1],
            ((t1 >> 8) & 0xff) as u8 ^ key[2],
            ((t2 >> 24) & 0xff) as u8 ^ key[3],
            ((t2 >> 16) & 0xff) as u8 ^ key[4],
            ((t2 >> 8) & 0xff) as u8 ^ key[5],
        ];

        let state = (u32::from(SBOX[0][sbox_bit(lrgstate[0] >> 2)])) << 28
            | (u32::from(SBOX[1][sbox_bit(((lrgstate[0] & 0x03) << 4) | (lrgstate[1] >> 4))]))
                << 24
            | (u32::from(SBOX[2][sbox_bit(((lrgstate[1] & 0x0f) << 2) | (lrgstate[2] >> 6))]))
                << 20
            | (u32::from(SBOX[3][sbox_bit(lrgstate[2] & 0x3f)])) << 16
            | (u32::from(SBOX[4][sbox_bit(lrgstate[3] >> 2)])) << 12
            | (u32::from(SBOX[5][sbox_bit(((lrgstate[3] & 0x03) << 4) | (lrgstate[4] >> 4))])) << 8
            | (u32::from(SBOX[6][sbox_bit(((lrgstate[4] & 0x0f) << 2) | (lrgstate[5] >> 6))])) << 4
            | u32::from(SBOX[7][sbox_bit(lrgstate[5] & 0x3f)]);

        bitnum_intl(state, 15, 0)
            | bitnum_intl(state, 6, 1)
            | bitnum_intl(state, 19, 2)
            | bitnum_intl(state, 20, 3)
            | bitnum_intl(state, 28, 4)
            | bitnum_intl(state, 11, 5)
            | bitnum_intl(state, 27, 6)
            | bitnum_intl(state, 16, 7)
            | bitnum_intl(state, 0, 8)
            | bitnum_intl(state, 14, 9)
            | bitnum_intl(state, 22, 10)
            | bitnum_intl(state, 25, 11)
            | bitnum_intl(state, 4, 12)
            | bitnum_intl(state, 17, 13)
            | bitnum_intl(state, 30, 14)
            | bitnum_intl(state, 9, 15)
            | bitnum_intl(state, 1, 16)
            | bitnum_intl(state, 7, 17)
            | bitnum_intl(state, 23, 18)
            | bitnum_intl(state, 13, 19)
            | bitnum_intl(state, 31, 20)
            | bitnum_intl(state, 26, 21)
            | bitnum_intl(state, 2, 22)
            | bitnum_intl(state, 8, 23)
            | bitnum_intl(state, 18, 24)
            | bitnum_intl(state, 12, 25)
            | bitnum_intl(state, 29, 26)
            | bitnum_intl(state, 5, 27)
            | bitnum_intl(state, 21, 28)
            | bitnum_intl(state, 10, 29)
            | bitnum_intl(state, 3, 30)
            | bitnum_intl(state, 24, 31)
    }

    fn des_crypt(input: &[u8], output: &mut [u8], key: &[[u8; 6]; 16]) {
        let (mut s0, mut s1) = initial_permutation(input);
        for round in key.iter().take(15) {
            let previous = s1;
            s1 = des_f(s1, round) ^ s0;
            s0 = previous;
        }
        s0 ^= des_f(s1, &key[15]);
        output.copy_from_slice(&inverse_permutation(s0, s1));
    }

    fn key_schedule(key: &[u8], schedule: &mut [[u8; 6]; 16], mode: Mode) {
        let mut c: u32 = 0;
        let mut d: u32 = 0;
        for (index, permutation) in KEY_PERM_C.iter().enumerate() {
            c |= bitnum(key, *permutation, 31 - index);
        }
        for (index, permutation) in KEY_PERM_D.iter().enumerate() {
            d |= bitnum(key, *permutation, 31 - index);
        }
        for (index, shift) in KEY_RND_SHIFT.iter().enumerate() {
            c = ((c << shift) | (c >> (28 - shift))) & 0xffff_fff0;
            d = ((d << shift) | (d >> (28 - shift))) & 0xffff_fff0;
            let target = if mode == Mode::Decrypt {
                15 - index
            } else {
                index
            };
            schedule[target] = [0u8; 6];
            for bit in 0..24 {
                schedule[target][bit / 8] |= bitnum_intr(c, KEY_COMPRESSION[bit], 7 - (bit % 8));
            }
            for bit in 24..48 {
                schedule[target][bit / 8] |=
                    bitnum_intr(d, KEY_COMPRESSION[bit] - 27, 7 - (bit % 8));
            }
        }
    }

    fn triple_des_decrypt_schedule(key: &[u8]) -> [[[u8; 6]; 16]; 3] {
        let mut schedule = [[[0u8; 6]; 16]; 3];
        key_schedule(&key[16..], &mut schedule[0], Mode::Decrypt);
        key_schedule(&key[8..], &mut schedule[1], Mode::Encrypt);
        key_schedule(&key[0..], &mut schedule[2], Mode::Decrypt);
        schedule
    }

    fn triple_des_crypt(input: &[u8], output: &mut [u8], schedule: &[[[u8; 6]; 16]; 3]) {
        let mut buffer = [0u8; 8];
        des_crypt(input, &mut buffer, &schedule[0]);
        des_crypt(&buffer, output, &schedule[1]);
        des_crypt(output, &mut buffer, &schedule[2]);
        output.copy_from_slice(&buffer);
    }

    /// 解密 QRC 密文（真实 `.qrc` 文件可直接传入）。
    ///
    /// 顺序：去 11 字节魔数 → 每个字节 XOR `XOR_KEY[i % 128]` → 每 8 字节坏 3DES 解密
    /// → zlib → UTF-8。没有命中魔数的输入按「已 XOR 过的裸密文」处理（公开实现里的
    /// 已知答案向量就是这种形态），这条路径保持与旧实现相同的纯 3DES 语义。
    pub fn decrypt(raw: &[u8]) -> Result<String, super::QrcError> {
        let (payload, has_magic) = match raw.strip_prefix(&super::QRC_MAGIC) {
            Some(payload) => (payload, true),
            None => (raw, false),
        };
        let payload = if has_magic {
            xor_payload(payload)
        } else {
            payload.to_vec()
        };
        if payload.is_empty() {
            return Err(super::QrcError::Empty);
        }
        if payload.len() % 8 != 0 {
            return Err(super::QrcError::Misaligned);
        }
        let schedule = triple_des_decrypt_schedule(QRC_KEY);
        let mut plain = Vec::with_capacity(payload.len());
        for block in payload.chunks_exact(8) {
            let mut output = [0u8; 8];
            triple_des_crypt(block, &mut output, &schedule);
            plain.extend_from_slice(&output);
        }
        let inflated =
            crate::support::inflate_zlib(&plain).map_err(|_| super::QrcError::InflateFailed)?;
        String::from_utf8(inflated).map_err(|_| super::QrcError::NotUtf8)
    }

    /// 对去掉魔数后的整个正文循环异或（XOR 是对称操作）。
    fn xor_payload(payload: &[u8]) -> Vec<u8> {
        payload
            .iter()
            .enumerate()
            .map(|(index, byte)| byte ^ XOR_KEY[index % XOR_KEY.len()])
            .collect()
    }

    /// 从 QRC XML 里取 `LyricContent` 属性并反转义。
    ///
    /// 真实文件解出来是 `<QrcInfos><LyricInfo LyricContent="[ti:...]&#10;[0,1974]..."/>`，
    /// 歌词正文用 `&#10;` 表示换行、`&quot;` 表示引号。
    pub fn extract_lyric_content(xml: &str) -> Option<String> {
        const KEY: &str = "LyricContent";
        let mut search_from = 0usize;
        while let Some(relative) = xml[search_from..].find(KEY) {
            let after_key = search_from + relative + KEY.len();
            search_from = after_key;
            let rest = xml[after_key..].trim_start();
            let Some(rest) = rest.strip_prefix('=') else {
                continue;
            };
            let rest = rest.trim_start();
            let Some(quote) = rest.chars().next() else {
                continue;
            };
            if quote != '"' && quote != '\'' {
                continue;
            }
            let body = &rest[quote.len_utf8()..];
            let Some(end) = body.find(quote) else {
                continue;
            };
            return Some(unescape_html(&body[..end]));
        }
        None
    }

    /// HTML 实体反转义：`&quot; &amp; &lt; &gt; &apos; &nbsp;` 与 `&#10;` / `&#x0A;`。
    ///
    /// 单遍扫描：`&amp;quot;` 只会变成 `&quot;`，不会被二次反转义。
    pub fn unescape_html(value: &str) -> String {
        let mut output = String::with_capacity(value.len());
        let mut rest = value;
        while let Some(index) = rest.find('&') {
            output.push_str(&rest[..index]);
            let tail = &rest[index..];
            let decoded = tail
                .find(';')
                .filter(|end| *end <= 10)
                .and_then(|end| decode_entity(&tail[1..end]).map(|decoded| (decoded, end)));
            match decoded {
                Some((decoded, end)) => {
                    output.push(decoded);
                    rest = &tail[end + 1..];
                }
                None => {
                    output.push('&');
                    rest = &rest[index + 1..];
                }
            }
        }
        output.push_str(rest);
        output
    }

    fn decode_entity(entity: &str) -> Option<char> {
        match entity {
            "quot" => return Some('"'),
            "amp" => return Some('&'),
            "lt" => return Some('<'),
            "gt" => return Some('>'),
            "apos" => return Some('\''),
            "nbsp" => return Some('\u{a0}'),
            _ => {}
        }
        let number = entity.strip_prefix('#')?;
        let code = match number
            .strip_prefix('x')
            .or_else(|| number.strip_prefix('X'))
        {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse::<u32>().ok()?,
        };
        char::from_u32(code)
    }
}

/// 去掉 QRC 的逐字标签 (start,duration)。
fn strip_word_tags(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'(' {
            if let Some(length) = word_tag_length(&bytes[index..]) {
                index += length;
                continue;
            }
        }
        let width = utf8_width(bytes[index]);
        let end = (index + width).min(bytes.len());
        output.push_str(&text[index..end]);
        index = end;
    }
    output
}

fn word_tag_length(bytes: &[u8]) -> Option<usize> {
    let mut index = 1usize;
    let start = index;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if index == start || index >= bytes.len() || bytes[index] != b',' {
        return None;
    }
    index += 1;
    let start = index;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if index == start || index >= bytes.len() || bytes[index] != b')' {
        return None;
    }
    Some(index + 1)
}

fn utf8_width(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first < 0xE0 {
        2
    } else if first < 0xF0 {
        3
    } else {
        4
    }
}

/// QRC 正文 → 标准 LRC（原版 qrc_text_to_lrc）。
///
/// `content` 可以是解密后的 QRC XML（自动取 `LyricContent`），也可以已经是纯正文。
/// 只输出带 [start,len] 的歌词行，时间轴原样保留（不会把第一句挪到 0 秒）。
/// 开头连续的元数据行（「歌名 - 歌手」、制作名单、版权声明）会被削掉；
/// 一旦遇到第一句正文就停止过滤，后面即使长得像「词：」也照常保留。
pub fn qrc_to_lrc(content: &str) -> Option<String> {
    let extracted;
    let body = if content.contains("LyricContent") {
        extracted = qrc::extract_lyric_content(content)?;
        extracted.as_str()
    } else {
        content
    };
    let title = header_value(body, "ti");
    let artist = header_value(body, "ar");
    let mut timed: Vec<(i64, String)> = Vec::new();
    for raw in body.lines() {
        let line = raw.trim();
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        let Some(close) = rest.find(']') else {
            continue;
        };
        let header = &rest[..close];
        let Some((start, _length)) = header.split_once(',') else {
            continue;
        };
        if start.is_empty() || !start.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Ok(start) = start.parse::<i64>() else {
            continue;
        };
        let text = strip_word_tags(&rest[close + 1..]);
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        timed.push((start, text.to_string()));
    }
    if timed.is_empty() {
        return None;
    }
    let mut first = first_lyric_index(&timed, title.as_deref(), artist.as_deref());
    if first >= timed.len() {
        log::warn!("QRC 开头 {} 行全是元数据，回退保留全部", timed.len());
        first = 0;
    }
    let mut lines = Vec::with_capacity(timed.len() - first);
    for (start, text) in &timed[first..] {
        lines.push(format!("{}{}", support::timestamp(*start), text));
    }
    Some(lines.join("\n"))
}

/// 跳过开头连续的元数据行；返回第一句正文的下标。
fn first_lyric_index(timed: &[(i64, String)], title: Option<&str>, artist: Option<&str>) -> usize {
    let mut index = 0usize;
    while index < timed.len() {
        let text = timed[index].1.as_str();
        let header = index == 0 && is_title_artist_line(text, title, artist);
        if !header && !is_credit_line(text) && !is_legal_line(text) {
            break;
        }
        index += 1;
    }
    index
}

/// 读 QRC 头部的 `[ti:...]` / `[ar:...]`。
fn header_value(body: &str, key: &str) -> Option<String> {
    for line in body.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        let Some(rest) = rest.strip_prefix(key) else {
            continue;
        };
        let Some(rest) = rest.strip_prefix(':') else {
            continue;
        };
        let Some(value) = rest.strip_suffix(']') else {
            continue;
        };
        let value = value.trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

/// 首行常见格式「歌名 - 歌手」：与 QRC 的 title/artist 对得上，或没有头部信息时按
/// 「短 - 短」两段式兜底。只看第一行。
fn is_title_artist_line(text: &str, title: Option<&str>, artist: Option<&str>) -> bool {
    let Some((left, right)) = text.split_once(" - ") else {
        return false;
    };
    let left = left.trim();
    let right = right.trim();
    if left.is_empty() || right.is_empty() {
        return false;
    }
    let title_hit = title.is_some_and(|title| {
        !title.is_empty() && (left == title || left.starts_with(title) || title.starts_with(left))
    });
    let artist_hit = artist.is_some_and(|artist| {
        !artist.is_empty() && (right == artist || right.ends_with(artist) || artist.contains(right))
    });
    if title.is_some() || artist.is_some() {
        return title_hit || artist_hit;
    }
    left.chars().count() <= 40
        && right.chars().count() <= 60
        && !text.contains('：')
        && !text.contains(':')
}

/// 常见制作名单标签（不区分 ASCII 大小写；`/` 分隔的复合标签逐个匹配）。
const CREDIT_LABELS: &[&str] = &[
    "词", "曲", "词曲", "词曲唱", "作词", "作曲", "编曲", "制作", "制作人", "制作统筹",
    "音乐总监", "音响总监", "声乐指导", "音乐工程", "声音编辑", "混音", "混音助理", "母带",
    "母带工程师", "录音", "录音师", "录音室", "录音棚", "弦乐", "弦乐统筹", "弦乐录音",
    "弦乐录音师", "吉他", "电吉他", "木吉他", "贝斯", "鼓", "键盘", "小号", "唢呐", "笛子",
    "二胡", "琵琶", "古筝", "和声", "和声编写", "和声演唱", "伴唱", "合唱", "人声", "童声",
    "演唱", "原唱", "监制", "出品", "出品人", "发行", "统筹", "企划", "策划", "推广",
    "推广营销", "营销", "封面", "设计", "视觉", "摄影", "OP", "SP", "版权", "导演", "剪辑",
    "制片", "编剧", "Producer", "Composer", "Lyricist", "Arranger", "Mix", "Master",
    "Guitar", "Bass", "Drums", "Vocals", "Recording", "Label", "Publisher", "Engineer",
    "Studio", "Design", "Cover", "Director", "A&R",
];

/// 「词：…」「制作人：…」「OP/SP：…」这类制作名单行。
fn is_credit_line(text: &str) -> bool {
    let Some((label, _)) = text.split_once([':', '：']) else {
        return false;
    };
    label.split('/').any(|part| {
        let part = part.trim();
        !part.is_empty()
            && CREDIT_LABELS
                .iter()
                .any(|label| label.eq_ignore_ascii_case(part))
    })
}

/// 版权/授权声明（「未经著作权人许可…违者必究」）。
fn is_legal_line(text: &str) -> bool {
    [
        "©", "版权", "未经许可", "未经授权", "著作权", "违者必究", "QQ音乐", "酷狗", "网易云",
    ]
    .iter()
    .any(|marker| text.contains(marker))
}

/// 一个 UIA 时钟标签的文本与包围盒。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockLabel {
    pub text: String,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// 在同一水平基线上配对「当前 / 总长」两个时钟（原版 _playback_clock_pair）。
///
/// 只考虑窗口下部 40% 的基线；同一基线上取最左与最右两个标签，
/// 位置与数值大小无关（快结束时当前时间可能大于列表里另一首歌的时长）。
pub fn playback_clock_pair(
    labels: &[ClockLabel],
    window_top: i32,
    window_bottom: i32,
) -> Option<(i64, i64)> {
    let height = (window_bottom - window_top).max(0);
    let tolerance = (height / 50).max(8);
    let bottom_edge = window_top + height * 3 / 5;

    let mut groups: Vec<(i32, Vec<&ClockLabel>)> = Vec::new();
    for label in labels {
        if support::parse_clock_ms(&label.text).is_none() {
            continue;
        }
        let center = (label.top + label.bottom) / 2;
        if let Some((representative, members)) = groups
            .iter_mut()
            .find(|(representative, _)| (center - *representative).abs() <= tolerance)
        {
            *representative = (*representative + center) / 2;
            members.push(label);
        } else {
            groups.push((center, vec![label]));
        }
    }

    let mut best: Option<(i32, i64, i64)> = None;
    for (center, members) in groups {
        if center < bottom_edge || members.len() < 2 {
            continue;
        }
        let left = members.iter().min_by_key(|label| label.left)?;
        let right = members.iter().max_by_key(|label| label.left)?;
        if left.left == right.left {
            continue;
        }
        let (Some(position), Some(duration)) = (
            support::parse_clock_ms(&left.text),
            support::parse_clock_ms(&right.text),
        ) else {
            continue;
        };
        match best {
            None => best = Some((center, position, duration)),
            Some((best_center, _, _)) if center > best_center => {
                best = Some((center, position, duration));
            }
            _ => {}
        }
    }
    best.map(|(_, position, duration)| (position, duration))
}

/// 按钮名 → 显式播放状态（原版按钮名判定）。
pub fn explicit_status(buttons: &[String]) -> Option<PlaybackStatus> {
    let mut pause_button = false;
    let mut play_button = false;
    for name in buttons {
        let normalized = name.trim().to_lowercase();
        if name.contains("暂停") || normalized.contains("pause") {
            pause_button = true;
        } else if name.contains("播放") || normalized.contains("play") {
            play_button = true;
        }
    }
    if pause_button {
        Some(PlaybackStatus::Playing)
    } else if play_button {
        Some(PlaybackStatus::Paused)
    } else {
        None
    }
}

/// 主窗口打分（原版 _choose_window）。
fn window_score(title: &str) -> i32 {
    let trimmed = title.trim();
    if trimmed.contains("桌面歌词") {
        return -1;
    }
    if trimmed.contains(" - ") {
        return 100;
    }
    let lower = trimmed.to_lowercase();
    if trimmed.is_empty() || lower == "qqmusic" || lower == "qq音乐" || lower == "qq music" {
        return 20;
    }
    0
}

/// 一次采样实际用的数据来源（真机取证与诊断用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadingSource {
    /// 还没读到任何东西（进程/窗口/会话都不可用）。
    None,
    /// 窗口 UIA：按钮名 + 时钟标签。
    Uia,
    /// GSMTC 里 AUMID 为 `QQMusic.exe` 的会话。
    GsmtcAumid,
}

impl ReadingSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Uia => "UIA",
            Self::GsmtcAumid => "GSMTC-AUMID",
        }
    }
}

/// QQ 音乐适配器。
pub struct QqMusicPlayer {
    clock: ClockFn,
    throttle: PollThrottle<PlayerSnapshot>,
    tracker: StatusTracker,
    /// 当前曲目的本地 QRC 歌词；换歌时整份丢弃。
    local_lrc: String,
    /// 本地歌词对应的曲目键；`None` 表示还没查过缓存。
    lyrics_track_key: Option<String>,
    qrc_cache: QrcCache,
    last: PlayerSnapshot,
    closed: bool,
    media: Option<Box<dyn PlayerAdapter>>,
    failures: u32,
    last_success: f64,
    source: ReadingSource,
}

impl Default for QqMusicPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl QqMusicPlayer {
    pub fn new() -> Self {
        let clock = monotonic_clock();
        let throttle = PollThrottle::new(POLL_INTERVAL_SECONDS, clock.clone());
        let qrc_cache = QrcCache::new(clock.clone());
        Self {
            clock,
            throttle,
            tracker: StatusTracker::new(QUIET_SECONDS),
            local_lrc: String::new(),
            lyrics_track_key: None,
            qrc_cache,
            last: PlayerSnapshot::unavailable("qqmusic", "QQ 音乐尚未连接"),
            closed: false,
            media: None,
            failures: 0,
            last_success: 0.0,
            source: ReadingSource::None,
        }
    }

    /// GSMTC 里属于 QQ 音乐自己的会话。
    ///
    /// 关键是 `for_aumid`：通用 `platform_player()` 读的是系统当前会话，
    /// 实测会读到浏览器里的 B 站视频；按 AUMID 过滤后只会是 QQ 的音乐。
    fn media(&mut self) -> &mut dyn PlayerAdapter {
        self.media
            .get_or_insert_with(|| Box::new(crate::gsmtc::GsmtcPlayer::for_aumid(AUMID)))
            .as_mut()
    }

    /// 降级读 GSMTC 的 QQ 会话；会话也不存在时保留诊断文案。
    fn degraded(&mut self, message: &str) -> PlayerSnapshot {
        let mut snapshot = self.media().poll();
        snapshot.player_id = "qqmusic".to_string();
        if snapshot.status == PlaybackStatus::Unavailable && snapshot.track.is_empty() {
            // AUMID 会话都没有（没在播放 / 没注册 SMTC）：这就是「不可用」。
            snapshot.error = Some(message.to_string());
            self.source = ReadingSource::None;
        } else {
            self.source = ReadingSource::GsmtcAumid;
        }
        snapshot
    }

    /// 最近一次采样实际走的路径。
    pub fn last_source(&self) -> ReadingSource {
        self.source
    }

    /// 用本地 QRC 缓存回填快照歌词。
    ///
    /// 三个出口（UIA 成功 / 降级 GSMTC / 宽限期沿用上一份）都收敛到 `poll` 里的这一次调用。
    /// 以 `track.key()` 为键：只在换歌时查一次缓存，之后每次 poll 都把同一份文本重新贴上去
    /// （歌词流水线只在 `lrc_text` 变化时重解析，重复填很便宜）；没命中就不动快照。
    fn apply_cached_lrc(&mut self, snapshot: &mut PlayerSnapshot) {
        if snapshot.track.title.is_empty() {
            return;
        }
        let key = snapshot.track.key();
        if self.lyrics_track_key.as_deref() != Some(key.as_str()) {
            self.lyrics_track_key = Some(key);
            self.local_lrc.clear();
            // 换歌那一拍如果 UIA 没读到时钟，duration 还是上一首的；用 0 表示「未知」，
            // 免得上一首的时长把正确文件按「时长不符」筛掉。
            let duration_ms =
                if self.last.duration_ms > 0 && snapshot.duration_ms == self.last.duration_ms {
                    0
                } else {
                    snapshot.duration_ms
                };
            if let Some(lrc) =
                self.qrc_cache
                    .load_lrc(&snapshot.track.title, &snapshot.track.artist, duration_ms)
            {
                self.local_lrc = lrc;
            }
        }
        if !self.local_lrc.is_empty() {
            if snapshot.lrc_text.is_empty() {
                snapshot.lrc_text = self.local_lrc.clone();
            }
            // 有整份本地时间轴时，播放器给的单行歌词会让位。
            snapshot.lyric_line.clear();
        }
    }

    /// 单测用：换成临时目录里的缓存（默认构造会读真实 USERPROFILE / APPDATA）。
    #[cfg(test)]
    fn with_qrc_cache(qrc_cache: QrcCache) -> Self {
        let clock = monotonic_clock();
        let throttle = PollThrottle::new(POLL_INTERVAL_SECONDS, clock.clone());
        Self {
            clock,
            throttle,
            tracker: StatusTracker::new(QUIET_SECONDS),
            local_lrc: String::new(),
            lyrics_track_key: None,
            qrc_cache,
            last: PlayerSnapshot::unavailable("qqmusic", "测试"),
            closed: false,
            media: None,
            failures: 0,
            last_success: 0.0,
            source: ReadingSource::None,
        }
    }

    #[cfg(windows)]
    fn observe(&mut self, now: f64) -> PlayerSnapshot {
        // 窗口优先，进程枚举只是加分项：
        // 正常桌面会话里 `process_ids` 能拿到 pid，就按 pid 精确绑定窗口；
        // 受限令牌下 Toolhelp 只枚举得到本容器内的进程（实测 42 / 420），
        // 但 `EnumWindows` 仍然能看到宿主机的窗口 —— 这时不能因为「看不见进程」
        // 就判不可用，直接按窗口类名找。
        let pids = crate::win32::process_ids(PROCESS_NAME);
        let candidates: Vec<_> = crate::win32::windows_of_class(WINDOW_CLASS)
            .into_iter()
            .filter(|window| window.visible)
            .filter(|window| pids.is_empty() || pids.contains(&window.pid))
            .collect();
        if pids.is_empty() && candidates.is_empty() {
            self.failures = 0;
            self.source = ReadingSource::None;
            return PlayerSnapshot::unavailable("qqmusic", "未找到 QQ 音乐，请先打开 QQ 音乐");
        }
        let window = candidates
            .iter()
            .filter(|window| window_score(&window.title) > 0)
            .max_by_key(|window| window_score(&window.title))
            .cloned();
        let Some(window) = window else {
            self.failures = 0;
            self.source = ReadingSource::None;
            return PlayerSnapshot::unavailable("qqmusic", "未找到 QQ 音乐主窗口");
        };
        let bounds = crate::win32::window_rect(window.hwnd()).unwrap_or((0, 0, 0, 0));
        match crate::uia_qq::observe(window.hwnd()) {
            // UIA 返回空观察不是成功：受限令牌下 `FindAll(Descendants)` 会返回 0 个
            // 元素（实测 QQ 窗口 descendants=0），若当成成功就会把「窗口标题 + 0 位置」
            // 冒充成真实播放进度。这里按读取失败处理，走失败计数 + 宽限期后降级。
            Some(observation) if observation.is_reading() => {
                self.failures = 0;
                self.last_success = now;
                self.source = ReadingSource::Uia;
                self.snapshot_from_observation(&window, observation, bounds, now)
            }
            Some(_) | None => {
                self.failures += 1;
                if self.failures > MAX_CONSECUTIVE_FAILURES
                    || now - self.last_success > FAILURE_GRACE_SECONDS
                {
                    self.degraded("QQ 音乐窗口不可用，已降级到 Windows 媒体会话")
                } else {
                    self.last.clone()
                }
            }
        }
    }

    /// 用一次**非空** UIA 观察拼快照（窗口标题给曲目，时钟给进度）。
    #[cfg(windows)]
    fn snapshot_from_observation(
        &mut self,
        window: &crate::win32::WindowInfo,
        observation: crate::uia_qq::Observation,
        bounds: (i32, i32, i32, i32),
        now: f64,
    ) -> PlayerSnapshot {
        let (artist, title) = support::split_artist_title(&window.title);
        let mut track = TrackInfo {
            title,
            artist,
            ..Default::default()
        };
        if track.is_empty() {
            let media = self.media().poll();
            track = media.track;
        }
        let explicit = explicit_status(&observation.buttons);
        let (mut position_ms, mut duration_ms) = (self.last.position_ms, self.last.duration_ms);
        if let Some((position, duration)) =
            playback_clock_pair(&observation.clocks, bounds.1, bounds.3)
        {
            position_ms = position;
            duration_ms = duration;
        }
        let status = self
            .tracker
            .update(explicit, &track.key(), position_ms, now);
        PlayerSnapshot {
            status,
            track,
            position_ms,
            duration_ms,
            rate: 1.0,
            lrc_text: String::new(),
            lyric_line: String::new(),
            lrc_invalidated: false,
            player_id: "qqmusic".to_string(),
            error: None,
        }
    }

    #[cfg(not(windows))]
    fn observe(&mut self, _now: f64) -> PlayerSnapshot {
        PlayerSnapshot::unavailable("qqmusic", "QQ 音乐适配仅支持 Windows")
    }
}

impl PlayerAdapter for QqMusicPlayer {
    fn id(&self) -> &'static str {
        "qqmusic"
    }

    fn poll(&mut self) -> PlayerSnapshot {
        if self.closed {
            return self.last.clone();
        }
        if !self.throttle.due() {
            return self.last.clone();
        }
        let mut snapshot = self.observe((self.clock)());
        self.apply_cached_lrc(&mut snapshot);
        self.throttle.store(snapshot.clone());
        self.last = snapshot.clone();
        snapshot
    }

    fn play_pause(&mut self) -> bool {
        self.media().play_pause()
    }

    fn pause(&mut self) -> bool {
        self.media().pause()
    }

    fn previous(&mut self) -> bool {
        self.media().previous()
    }

    fn next(&mut self) -> bool {
        self.media().next()
    }

    fn seek(&mut self, position_ms: u64) -> bool {
        self.media().seek(position_ms)
    }

    fn close(&mut self) {
        self.closed = true;
        self.throttle.clear();
        self.local_lrc.clear();
        self.lyrics_track_key = None;
        if let Some(media) = self.media.as_mut() {
            media.close();
        }
        self.source = ReadingSource::None;
        self.last = PlayerSnapshot::unavailable("qqmusic", "QQ 音乐适配器已关闭");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 公开实现 README 里的已知答案向量，解密结果是带属性头的 QRC 歌词。
    const SAMPLE_HEX: &str = "61EA2D770702AE2B2B52DA9EDDEC07BB35F01431C529E8AE46B70CD635C127867E1AB832ABFF18CF7AABF1313EF7EF537021F03A5E957206";

    fn hex_to_bytes(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect();
        digits
            .chunks_exact(2)
            .map(|pair| {
                let high = (pair[0] as char).to_digit(16).unwrap();
                let low = (pair[1] as char).to_digit(16).unwrap();
                (high * 16 + low) as u8
            })
            .collect()
    }

    #[test]
    fn qrc_known_answer_decrypts_and_converts() {
        let cipher = hex_to_bytes(SAMPLE_HEX);
        let text = qrc::decrypt(&cipher).expect("已知向量应解密成功");
        assert!(text.contains('['), "解出的歌词应带时间标签: {text:?}");
        let lrc = qrc_to_lrc(&text).expect("应能转成 LRC");
        assert_eq!(lrc, "[00:00.000]Hello World");
        assert!(!lrc.contains('('), "逐字标签应被删除: {lrc:?}");
    }

    #[test]
    fn qrc_conversion_keeps_timestamps_and_strips_word_tags() {
        let content = "[ti:某歌]\n[1000,2000]第一句(0,500)哦(500,500)\n[3000,2000]第二句";
        assert_eq!(
            qrc_to_lrc(content).as_deref(),
            Some("[00:01.000]第一句哦\n[00:03.000]第二句")
        );
        assert_eq!(qrc_to_lrc("[ti:只有头]\n[ar:某人]"), None);
    }

    #[test]
    fn qrc_rejects_bad_inputs() {
        assert_eq!(qrc::decrypt(&[]), Err(QrcError::Empty));
        assert_eq!(qrc::decrypt(&[1, 2, 3]), Err(QrcError::Misaligned));
        assert!(qrc::decrypt(&[0u8; 8]).is_err(), "随机块不应解出合法歌词");
    }

    #[test]
    fn clock_pair_uses_the_bottom_baseline_not_the_playlist() {
        let labels = vec![
            ClockLabel {
                text: "04:00".into(),
                left: 40,
                top: 80,
                right: 80,
                bottom: 100,
            },
            ClockLabel {
                text: "10:00".into(),
                left: 40,
                top: 110,
                right: 80,
                bottom: 130,
            },
            ClockLabel {
                text: "03:21".into(),
                left: 100,
                top: 700,
                right: 150,
                bottom: 720,
            },
            ClockLabel {
                text: "04:12".into(),
                left: 700,
                top: 701,
                right: 760,
                bottom: 721,
            },
        ];
        assert_eq!(
            playback_clock_pair(&labels, 0, 800),
            Some((201_000, 252_000))
        );
    }

    #[test]
    fn clock_pair_assigns_by_position_not_by_value() {
        // 当前时间（05:00）大于另一首歌的时长（04:00），仍应按左右分配。
        let labels = vec![
            ClockLabel {
                text: "05:00".into(),
                left: 100,
                top: 700,
                right: 150,
                bottom: 720,
            },
            ClockLabel {
                text: "04:00".into(),
                left: 700,
                top: 700,
                right: 750,
                bottom: 720,
            },
        ];
        assert_eq!(
            playback_clock_pair(&labels, 0, 800),
            Some((300_000, 240_000))
        );
        assert_eq!(playback_clock_pair(&labels[..1], 0, 800), None);
    }

    #[test]
    fn window_scoring_prefers_track_titles() {
        assert_eq!(window_score("某人 - 某首歌"), 100);
        assert_eq!(window_score("QQ音乐"), 20);
        assert_eq!(window_score(""), 20);
        assert_eq!(window_score("桌面歌词"), -1);
    }

    #[test]
    fn buttons_map_to_explicit_status() {
        assert_eq!(
            explicit_status(&["暂停".to_string()]),
            Some(PlaybackStatus::Playing)
        );
        assert_eq!(
            explicit_status(&["播放".to_string()]),
            Some(PlaybackStatus::Paused)
        );
        assert_eq!(explicit_status(&["下一首".to_string()]), None);
    }

    #[test]
    fn an_empty_uia_observation_is_not_a_successful_read() {
        // 受限环境里 UIA 会返回 0 个元素；把空观察当成功就会用窗口标题 + 0 位置
        // 冒充真实曲目与进度，`observe` 里的判定必须能拒绝它。
        assert!(!crate::uia_qq::Observation::default().is_reading());
        assert!(crate::uia_qq::Observation {
            buttons: vec!["暂停".to_string()],
            clocks: Vec::new(),
        }
        .is_reading());
    }

    /// 真机取证（只读）。轮询 16 轮 × 0.9 s，足够跨过 2.5 s 的宽限期，
    /// 从而观察到「UIA 读不到 → 降级到 GSMTC AUMID 会话」的完整路径。
    ///
    /// 只调 `poll()`：不调 play_pause / pause / next / seek，不会让播放器出声。
    #[test]
    #[ignore = "需要本机运行 QQ 音乐，并允许 UI Automation 读取播放条"]
    fn real_machine_reads_current_track() {
        #[cfg(windows)]
        {
            let pids = crate::win32::process_ids(PROCESS_NAME);
            println!(
                "qqmusic diagnostics: process_ids({PROCESS_NAME})={pids:?}（{} 个）",
                pids.len()
            );
            for window in crate::win32::windows_of_class(WINDOW_CLASS) {
                println!(
                    "qqmusic diagnostics: window class={:?} pid={} visible={} title={:?}",
                    window.class, window.pid, window.visible, window.title
                );
            }
            let mut probe = crate::gsmtc::GsmtcPlayer::for_aumid(AUMID);
            let probe_snapshot = probe.poll();
            println!(
                "qqmusic diagnostics: AUMID={AUMID:?} session status={:?} title={:?} artist={:?} album={:?} position={}ms",
                probe_snapshot.status,
                probe_snapshot.track.title,
                probe_snapshot.track.artist,
                probe_snapshot.track.album,
                probe_snapshot.position_ms
            );
            probe.close();
        }

        let mut player = QqMusicPlayer::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut sources: Vec<&'static str> = Vec::new();
        for round in 0..16 {
            let snapshot = player.poll();
            let source = player.last_source().as_str();
            if !sources.contains(&source) {
                sources.push(source);
            }
            println!(
                "qqmusic round {round}: source={source} status={:?} title={:?} artist={:?} \
                 album={:?} position={}ms duration={}ms error={:?}",
                snapshot.status,
                snapshot.track.title,
                snapshot.track.artist,
                snapshot.track.album,
                snapshot.position_ms,
                snapshot.duration_ms,
                snapshot.error
            );
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(900));
        }
        println!("qqmusic diagnostics: 出现过的数据来源={sources:?}（UIA / GSMTC-AUMID）");
        player.close();
    }

    /// 真实样本（3403 字节，黄子弘凡 - 女鞋 (Live)）。
    const NVXIE_QRC: &[u8] = include_bytes!("../testdata/qrc/nvxie_qm.qrc");

    struct TempDir {
        path: std::path::PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let index = COUNTER.fetch_add(1, Ordering::SeqCst);
            // 本机沙箱不允许 cargo 子进程写 %TEMP%（AccessDenied），放到 crate 的 target 下。
            let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join("qq-lyrics-tests")
                .join(format!("{}-{index}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path)
                .unwrap_or_else(|error| panic!("临时目录 {path:?} 应能创建: {error}"));
            Self { path }
        }

        fn write(&self, name: &str, bytes: &[u8]) {
            std::fs::write(self.path.join(name), bytes).expect("临时文件应能写入");
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn configured_cache(directory: &std::path::Path) -> QrcCache {
        QrcCache::with_directories(monotonic_clock(), vec![directory.to_path_buf()])
    }

    fn snapshot_for(title: &str, artist: &str, duration_ms: i64) -> PlayerSnapshot {
        PlayerSnapshot {
            track: TrackInfo {
                title: title.to_string(),
                artist: artist.to_string(),
                ..Default::default()
            },
            duration_ms,
            ..Default::default()
        }
    }

    /// LRC 里是否残留 \`(数字,数字)\` 形态的逐字标签（标题里的 \`(Live)\` 不算）。
    fn has_word_tag(text: &str) -> bool {
        let bytes = text.as_bytes();
        (0..bytes.len())
            .any(|index| bytes[index] == b'(' && word_tag_length(&bytes[index..]).is_some())
    }

    /// LRC 行必须以 `[mm:ss.xxx]` 开头（11 个字符的时间轴）。
    fn starts_with_timestamp(line: &str) -> bool {
        let bytes = line.as_bytes();
        bytes.len() >= 11
            && bytes[0] == b'['
            && bytes[3] == b':'
            && bytes[6] == b'.'
            && bytes[10] == b']'
            && [1usize, 2, 4, 5, 7, 8, 9]
                .iter()
                .all(|&index| bytes[index].is_ascii_digit())
    }

    #[test]
    fn real_qrc_fixture_decodes_and_converts() {
        let xml = qrc::decrypt(NVXIE_QRC).expect("真实样本应解密成功");
        assert!(
            xml.contains("LyricContent"),
            "解出的应是 QRC XML: {:.120}",
            xml
        );
        let content = qrc::extract_lyric_content(&xml).expect("XML 里应有 LyricContent");
        assert!(content.contains("[ti:女鞋]"), "应带属性头: {:.80}", content);
        assert!(
            content.contains("[0,1974]女(0,282)鞋"),
            "LyricContent 保留逐字标签: {:.200}",
            content
        );

        let lrc = qrc_to_lrc(&xml).expect("XML 应能直接转 LRC");
        let lines: Vec<&str> = lrc.lines().collect();
        assert_eq!(
            lines.first().copied(),
            Some("[00:24.611]你在故事的扉页"),
            "开头 14 行是歌名/制作名单，应被削掉，正文时间轴保持原值"
        );
        assert_eq!(lines.len(), 32, "过滤后应剩 32 行正文，实际 {}", lines.len());
        assert!(
            lines.iter().all(|line| starts_with_timestamp(line)),
            "每行都必须带 [mm:ss.xxx] 时间轴: {lines:?}"
        );
        assert!(!has_word_tag(&lrc), "逐字标签应被删除");
        assert_eq!(
            qrc_to_lrc(&content).as_deref(),
            Some(lrc.as_str()),
            "纯正文与 XML 应得到同样的 LRC"
        );
    }

    /// 真实样本（6251 字节，浮萍草/东北宣传队 - 松花）：开头是整段制作名单 + 版权声明。
    const SONGHUA_QRC: &[u8] = include_bytes!("../testdata/qrc/songhua_qm.qrc");

    #[test]
    fn real_songhua_qrc_drops_leading_metadata_block() {
        let xml = qrc::decrypt(SONGHUA_QRC).expect("真实样本应解密成功");
        let lrc = qrc_to_lrc(&xml).expect("应能转成 LRC");
        let lines: Vec<&str> = lrc.lines().collect();
        println!("songhua lrc lines={}", lines.len());
        for (index, line) in lines.iter().take(3).enumerate() {
            println!("songhua lrc[{index}]={line:?}");
        }
        assert!(lines.len() < 98, "元数据行应被削掉，实际 {} 行", lines.len());
        assert_eq!(lines.first().copied(), Some("[00:09.910]小皮球 架脚踢"));
        assert_ne!(
            lines.first().copied(),
            Some("[00:00.000]松花 - 浮萍草/东北宣传队"),
            "首行应是正文而不是「歌名 - 歌手」"
        );
        assert_eq!(lines.len(), 75);
        assert!(
            lines.iter().all(|line| starts_with_timestamp(line)),
            "每行都必须带 [mm:ss.xxx] 时间轴"
        );
        assert!(
            lines
                .iter()
                .all(|line| !line.contains("词：") && !line.contains("著作权")),
            "制作名单和版权声明不应出现在歌词里"
        );
    }

    /// 只削开头连续块：正文开始后即使长得像制作名单也保留。
    #[test]
    fn qrc_conversion_trims_only_the_leading_metadata_block() {
        let content = "[ti:某歌]\n[ar:某人]\n[0,1000]某歌 - 某人\n[1000,1000]词：甲\n[2000,1000]曲：乙\n[3000,1000]第一句歌词\n[4000,1000]作词：这不是制作名单";
        assert_eq!(
            qrc_to_lrc(content).as_deref(),
            Some("[00:03.000]第一句歌词\n[00:04.000]作词：这不是制作名单"),
            "遇到第一句正文后应立即停止过滤"
        );
    }

    /// 全部行都像元数据时回退保留全部（并记 warn），不能返回空歌词。
    #[test]
    fn qrc_conversion_keeps_all_lines_when_everything_looks_like_metadata() {
        assert_eq!(
            qrc_to_lrc("[0,1000]词：甲\n[1000,1000]曲：乙").as_deref(),
            Some("[00:00.000]词：甲\n[00:01.000]曲：乙")
        );
    }

    /// 没有制作名单时，「歌名 - 歌手」首行也按元数据削掉。
    #[test]
    fn qrc_conversion_drops_the_header_line_without_credits() {
        assert_eq!(
            qrc_to_lrc("[ti:某歌]\n[ar:某人]\n[0,1000]某歌 - 某人\n[1000,1000]第一句").as_deref(),
            Some("[00:01.000]第一句")
        );
    }

    #[test]
    fn qrc_magic_is_eleven_bytes_and_alignment_is_checked_after_stripping() {
        assert_eq!(QRC_MAGIC.len(), 11);
        assert_eq!(
            (NVXIE_QRC.len() - QRC_MAGIC.len()) % 8,
            0,
            "真实样本去掉 11 字节魔数后应 8 字节对齐"
        );
        // 第 12 个字节属于密文（0x78），跳过去会错位 → Misaligned。
        assert_eq!(NVXIE_QRC[11], 0x78);
        assert_eq!(
            qrc::decrypt(&NVXIE_QRC[12..]),
            Err(QrcError::Misaligned),
            "多跳一个字节必然错位"
        );
        assert_eq!(qrc::decrypt(&QRC_MAGIC), Err(QrcError::Empty));
        let mut truncated = QRC_MAGIC.to_vec();
        truncated.extend_from_slice(&[0u8; 3]);
        assert_eq!(qrc::decrypt(&truncated), Err(QrcError::Misaligned));
    }

    #[test]
    fn cached_qrc_lrc_is_attached_and_cleared_on_track_change() {
        let temp = TempDir::new();
        temp.write("A - 歌 - 200 - 专辑_qm.qrc", NVXIE_QRC);
        let mut player = QqMusicPlayer::with_qrc_cache(configured_cache(&temp.path));

        let mut snapshot = snapshot_for("歌", "A", 200_000);
        snapshot.lyric_line = "播放器给的单行".to_string();
        player.apply_cached_lrc(&mut snapshot);
        assert!(
            snapshot.lrc_text.starts_with("[00:24.611]你在故事的扉页"),
            "命中缓存后应填整份 LRC: {:?}",
            snapshot.lrc_text
        );
        assert_eq!(snapshot.lrc_text.lines().count(), 32);
        assert!(
            snapshot.lyric_line.is_empty(),
            "有整份时间轴时单行歌词应清空"
        );

        // 同一首继续 poll：每次都重新贴同一份文本（pipeline 只在变化时重解析）。
        let mut again = snapshot_for("歌", "A", 200_000);
        player.apply_cached_lrc(&mut again);
        assert_eq!(again.lrc_text, snapshot.lrc_text);

        // 播放器自己给了整份 LRC：不覆盖。
        let mut provided = snapshot_for("歌", "A", 200_000);
        provided.lrc_text = "[00:00.000]播放器给的".to_string();
        provided.lyric_line = "单行".to_string();
        player.apply_cached_lrc(&mut provided);
        assert_eq!(provided.lrc_text, "[00:00.000]播放器给的");
        assert!(provided.lyric_line.is_empty());

        // 换歌：上一首的文本必须清掉；缓存里没有就保持为空。
        player.last = snapshot.clone();
        let mut next = snapshot_for("别的歌", "A", 200_000);
        player.apply_cached_lrc(&mut next);
        assert!(
            next.lrc_text.is_empty(),
            "换歌后不应残留上一首的歌词: {:?}",
            next.lrc_text
        );
    }

    #[test]
    fn stale_duration_from_previous_track_does_not_hide_lyrics() {
        let temp = TempDir::new();
        temp.write("A - 歌 - 200 - 专辑_qm.qrc", NVXIE_QRC);
        let mut player = QqMusicPlayer::with_qrc_cache(configured_cache(&temp.path));

        // 上一首 300 s；换歌那一拍 UIA 没读到时钟，快照里的 duration 还是 300 s。
        player.last = snapshot_for("上一首", "A", 300_000);
        let mut snapshot = snapshot_for("歌", "A", 300_000);
        player.apply_cached_lrc(&mut snapshot);
        assert!(
            snapshot.lrc_text.starts_with("[00:24.611]"),
            "不应被上一首的时长按「时长不符」筛掉: {:?}",
            snapshot.lrc_text
        );
    }

    /// 真实文件取证：直接读本机 QQ 音乐缓存里的《女鞋 (Live)》并解码。
    #[test]
    #[ignore = "需要本机 D:\\QQMusicCache 里的真实 .qrc 样本"]
    fn real_machine_qrc_file_decodes() {
        let path = std::path::Path::new(
            "D:/QQMusicCache/QQMusicLyricNew/黄子弘凡 - 女鞋 (Live) - 242 - 音乐缘计划3 第2期_qm.qrc",
        );
        let Ok(raw) = std::fs::read(path) else {
            println!(
                "跳过：本机没有 {}（需要先播放/下载过这首歌）",
                path.display()
            );
            return;
        };
        println!("qrc real file: bytes={}", raw.len());
        let xml = qrc::decrypt(&raw).expect("真实样本应解密成功");
        println!(
            "qrc real xml: bytes={} head={:?}",
            xml.len(),
            xml.chars().take(100).collect::<String>()
        );
        let content = qrc::extract_lyric_content(&xml).expect("XML 里应有 LyricContent");
        println!(
            "qrc real lyric content: bytes={} head={:?}",
            content.len(),
            content.chars().take(100).collect::<String>()
        );
        let lrc = qrc_to_lrc(&xml).expect("应能转成 LRC");
        let lines: Vec<&str> = lrc.lines().collect();
        println!(
            "qrc real lrc: lines={} first={:?} second={:?}",
            lines.len(),
            lines.first(),
            lines.get(1)
        );
        assert_eq!(lines.len(), 32);
        assert_eq!(lines.first().copied(), Some("[00:24.611]你在故事的扉页"));
    }
}

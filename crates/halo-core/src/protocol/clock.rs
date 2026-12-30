//! TempoHub 音响校时。能力位按官方 D8 的 B20、B21、B26 顺序判定。
use super::{build_frame, Command, DeviceProtocol, REPORT_SIZE};
use crate::error::{HaloError, HaloResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockFormat {
    UnixSeconds,
    LocalTime,
    LocalDateTime,
}

pub fn features_query() -> HaloResult<[u8; REPORT_SIZE]> {
    build_frame(DeviceProtocol::Ec, Command::FeaturesQuery, &[])
}

pub fn clock_format(features: &[u8]) -> Option<ClockFormat> {
    if features.get(20).is_some_and(|b| b & 0x20 != 0) {
        Some(ClockFormat::UnixSeconds)
    } else if features.get(21).is_some_and(|b| b & 0x01 != 0) {
        Some(ClockFormat::LocalTime)
    } else if features.get(26).is_some_and(|b| b & 0x08 != 0) {
        Some(ClockFormat::LocalDateTime)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
pub struct ClockSample {
    pub unix_seconds: u64,
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl ClockSample {
    pub fn report(self, format: ClockFormat) -> HaloResult<[u8; REPORT_SIZE]> {
        let build = |payload: &[u8]| build_frame(DeviceProtocol::Ec, Command::ClockSet, payload);
        if format == ClockFormat::UnixSeconds {
            let seconds = u32::try_from(self.unix_seconds)
                .map_err(|_| HaloError::protocol("时间超出音响支持范围"))?;
            return build(&seconds.to_be_bytes());
        }
        if self.hour > 23 || self.minute > 59 || self.second > 59 {
            return Err(HaloError::protocol("系统时间无效"));
        }
        // 制式 0 保留设备设置，小时始终用 0–23，最后一字节区分上午和下午。
        let [hi, lo] = self.year.to_be_bytes();
        let data = [
            hi,
            lo,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
            0,
            u8::from(self.hour >= 12),
        ];
        if format == ClockFormat::LocalTime {
            build(&data[4..])
        } else {
            build(&data)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::parse_frame;

    const SAMPLE: ClockSample = ClockSample {
        unix_seconds: 0x12345678,
        year: 2026,
        month: 12,
        day: 29,
        hour: 12,
        minute: 34,
        second: 56,
    };

    #[test]
    fn capability_order_and_truncated_replies() {
        let mut bits = [0; 27];
        bits[26] = 8;
        assert_eq!(clock_format(&bits[..26]), None);
        assert_eq!(clock_format(&bits), Some(ClockFormat::LocalDateTime));
        bits[21] = 1;
        assert_eq!(clock_format(&bits), Some(ClockFormat::LocalTime));
        bits[20] = 32;
        assert_eq!(clock_format(&bits), Some(ClockFormat::UnixSeconds));
        assert_eq!(clock_format(&[]), None);
    }

    #[test]
    fn clock_reports_use_network_order_and_preserve_display_format() {
        let payload = |format| {
            parse_frame(&SAMPLE.report(format).unwrap())
                .unwrap()
                .payload
        };
        assert_eq!(payload(ClockFormat::UnixSeconds), [0x12, 0x34, 0x56, 0x78]);
        assert_eq!(payload(ClockFormat::LocalTime), [12, 34, 56, 0, 1]);
        assert_eq!(
            payload(ClockFormat::LocalDateTime),
            [7, 234, 12, 29, 12, 34, 56, 0, 1]
        );
        let midnight = ClockSample { hour: 0, ..SAMPLE };
        let report = midnight.report(ClockFormat::LocalTime).unwrap();
        assert_eq!(
            &report[..11],
            &[0x2e, 0xaa, 0xec, 0x77, 0, 5, 0, 34, 56, 0, 0]
        );
    }
}

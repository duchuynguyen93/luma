//! Sunrise and sunset with the formulas of the NOAA Solar Calculator spreadsheet
//! (<https://gml.noaa.gov/grad/solcalc/calcdetails.html>). Pure, no network.

/// Zenith of the sun's centre at sunrise/sunset: 90 degrees plus refraction and solar radius.
const ZENITH_DEG: f64 = 90.833;

/// A civil (proleptic Gregorian) date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl Date {
    pub fn new(year: i32, month: u32, day: u32) -> Self {
        Self { year, month, day }
    }

    /// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
    pub fn to_days(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = i64::from(self.month);
        let mp = if m > 2 { m - 3 } else { m + 9 };
        let doy = (153 * mp + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }
}

/// Minutes after local midnight; `None` when the sun does not rise or set that day (polar).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunTimes {
    pub sunrise: Option<f64>,
    pub sunset: Option<f64>,
}

/// Sun times of the local date `days` (days since 1970-01-01) at `lat`/`lon` (east positive), for
/// a clock `utc_offset_min` ahead of UTC.
pub fn sun_times(days: i64, lat: f64, lon: f64, utc_offset_min: i32) -> SunTimes {
    let offset = f64::from(utc_offset_min);
    // Julian day of local noon.
    let jd = days as f64 + 2_440_587.5 + 0.5 - offset / 1440.0;
    let t = (jd - 2_451_545.0) / 36_525.0;

    let mean_long = (280.46646 + t * (36_000.769_83 + t * 0.000_303_2)).rem_euclid(360.0);
    let mean_anom = 357.52911 + t * (35_999.050_29 - 0.000_153_7 * t);
    let ecc = 0.016_708_634 - t * (0.000_042_037 + 0.000_000_126_7 * t);
    let m = mean_anom.to_radians();
    let centre = m.sin() * (1.914_602 - t * (0.004_817 + 0.000_014 * t))
        + (2.0 * m).sin() * (0.019_993 - 0.000_101 * t)
        + (3.0 * m).sin() * 0.000_289;
    let omega = (125.04 - 1_934.136 * t).to_radians();
    let app_long = (mean_long + centre - 0.005_69 - 0.004_78 * omega.sin()).to_radians();
    let mean_obliq =
        23.0 + (26.0 + (21.448 - t * (46.815 + t * (0.000_59 - t * 0.001_813))) / 60.0) / 60.0;
    let obliq = (mean_obliq + 0.002_56 * omega.cos()).to_radians();
    let declination = (obliq.sin() * app_long.sin()).asin();

    let y = (obliq / 2.0).tan().powi(2);
    let l = mean_long.to_radians();
    let eq_of_time = 4.0
        * (y * (2.0 * l).sin() - 2.0 * ecc * m.sin() + 4.0 * ecc * y * m.sin() * (2.0 * l).cos()
            - 0.5 * y * y * (4.0 * l).sin()
            - 1.25 * ecc * ecc * (2.0 * m).sin())
        .to_degrees();

    let lat = lat.to_radians();
    let cos_ha = ZENITH_DEG.to_radians().cos() / (lat.cos() * declination.cos())
        - lat.tan() * declination.tan();
    if !(-1.0..=1.0).contains(&cos_ha) {
        return SunTimes {
            sunrise: None,
            sunset: None,
        };
    }
    let half_day = cos_ha.acos().to_degrees() * 4.0;
    let noon = 720.0 - 4.0 * lon - eq_of_time + offset;
    SunTimes {
        sunrise: Some(noon - half_day),
        sunset: Some(noon + half_day),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values: published by https://api.sunrise-sunset.org/json (fetched 2026-12-22,
    // `formatted=0`, UTC), converted to Vietnam time (UTC+7). This is an implementation
    // independent of ours. E.g. for Hanoi 2026-06-21 it answers
    // sunrise 2026-06-20T22:15:58Z, sunset 2026-06-21T11:40:45Z.
    fn check(date: Date, lat: f64, lon: f64, rise: (u32, u32, u32), set: (u32, u32, u32)) {
        let got = sun_times(date.to_days(), lat, lon, 7 * 60);
        let min = |(h, m, s): (u32, u32, u32)| f64::from(h * 60 + m) + f64::from(s) / 60.0;
        let (r, s) = (got.sunrise.unwrap(), got.sunset.unwrap());
        assert!((r - min(rise)).abs() <= 2.0, "sunrise {r} vs {}", min(rise));
        assert!((s - min(set)).abs() <= 2.0, "sunset {s} vs {}", min(set));
    }

    #[test]
    fn hanoi_solstices() {
        check(
            Date::new(2026, 6, 21),
            21.03,
            105.85,
            (5, 15, 58),
            (18, 40, 45),
        );
        check(
            Date::new(2026, 12, 21),
            21.03,
            105.85,
            (6, 28, 50),
            (17, 20, 11),
        );
    }

    #[test]
    fn ho_chi_minh_city_solstices() {
        check(
            Date::new(2026, 6, 21),
            10.82,
            106.63,
            (5, 32, 27),
            (18, 18, 1),
        );
        check(
            Date::new(2026, 12, 21),
            10.82,
            106.63,
            (6, 6, 36),
            (17, 36, 11),
        );
    }

    #[test]
    fn days_from_civil() {
        assert_eq!(Date::new(1970, 1, 1).to_days(), 0);
        assert_eq!(Date::new(2024, 2, 29).to_days(), 19_782);
        assert_eq!(Date::new(2026, 6, 21).to_days(), 20_625);
    }

    #[test]
    fn polar_day_and_night_have_no_times() {
        for month in [6, 12] {
            let t = sun_times(Date::new(2026, month, 21).to_days(), 78.0, 15.0, 60);
            assert_eq!(t.sunrise, None);
            assert_eq!(t.sunset, None);
        }
    }
}

//! WHO Child Growth Standards percentile reference data for ages 0-24 months.
//!
//! Values are the 5th, 50th and 95th smoothed percentiles from the WHO
//! Multicentre Growth Reference Study (2006), in kilograms for weight and
//! centimetres for length/height and head circumference. The tables were
//! downloaded from the CDC's published WHO birth-to-24-months percentile
//! CSV files (https://www.cdc.gov/growthcharts/who-data-files.htm).
//! WHO data is freely available for child health monitoring; attribution
//! is given here and in the Insights chart note. This is informational only
//! and is not medical advice.

/// Number of monthly reference points (ages 0 through 24 months).
pub const REFERENCE_MONTHS: usize = 25;

/// Message key for the WHO source note shown with percentile charts.
pub const SOURCE_NOTE_KEY: &str = "growth.source_note";

#[derive(Clone, Debug)]
pub struct PercentileTable {
    pub p5: [f64; REFERENCE_MONTHS],
    pub p50: [f64; REFERENCE_MONTHS],
    pub p95: [f64; REFERENCE_MONTHS],
}

impl PercentileTable {
    /// Reference value at an age in months, linearly interpolated between
    /// whole months. Returns `None` outside 0-24 months.
    pub fn value(&self, percentile: Percentile, age_months: f64) -> Option<f64> {
        let table = match percentile {
            Percentile::P5 => &self.p5,
            Percentile::P50 => &self.p50,
            Percentile::P95 => &self.p95,
        };
        if !(0.0..=24.0).contains(&age_months) {
            return None;
        }
        let index = age_months.floor() as usize;
        let frac = age_months - index as f64;
        let low = table[index.min(REFERENCE_MONTHS - 1)];
        if frac <= 0.0 || index >= REFERENCE_MONTHS - 1 {
            return Some(low);
        }
        Some(low + (table[index + 1] - low) * frac)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Percentile {
    P5,
    P50,
    P95,
}

impl Percentile {
    pub fn label(self) -> &'static str {
        match self {
            Percentile::P5 => "5th",
            Percentile::P50 => "50th",
            Percentile::P95 => "95th",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EstimateBand {
    Below5,
    Between5And50,
    Between50And95,
    Above95,
}

/// Approximate percentile for one measurement. The value is interpolated
/// between the 5th, 50th and 95th reference points, so it is a rough estimate
/// only and should be labelled as approximate in the UI.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    pub percentile: f64,
    pub band: EstimateBand,
}

/// Approximate age in months between `birth` and `at`.
pub fn age_months_at(birth: chrono::NaiveDate, at: chrono::NaiveDate) -> f64 {
    (at - birth).num_days() as f64 / 30.4375
}

/// Estimates the WHO percentile for a value of `metric` ("weight", "height"
/// or "head") for a child of `sex` at `age_months`. Returns `None` when the
/// table or age is outside the 0-24 months reference range.
pub fn estimate(metric: &str, sex: &str, age_months: f64, value: f64) -> Option<Estimate> {
    let table = table(metric, sex)?;
    if !age_months.is_finite() || !value.is_finite() {
        return None;
    }
    let p5 = table.value(Percentile::P5, age_months)?;
    let p50 = table.value(Percentile::P50, age_months)?;
    let p95 = table.value(Percentile::P95, age_months)?;
    if p50 <= p5 || p95 <= p50 {
        return None;
    }
    if value <= p5 {
        Some(Estimate {
            percentile: 5.0,
            band: EstimateBand::Below5,
        })
    } else if value <= p50 {
        Some(Estimate {
            percentile: 5.0 + (value - p5) / (p50 - p5) * 45.0,
            band: EstimateBand::Between5And50,
        })
    } else if value <= p95 {
        Some(Estimate {
            percentile: 50.0 + (value - p50) / (p95 - p50) * 45.0,
            band: EstimateBand::Between50And95,
        })
    } else {
        Some(Estimate {
            percentile: 95.0,
            band: EstimateBand::Above95,
        })
    }
}

/// Returns the percentile reference table for a metric and sex.
/// `metric` is "weight", "height" or "head"; `sex` is "male" or "female".
pub fn table(metric: &str, sex: &str) -> Option<&'static PercentileTable> {
    let sex = match sex {
        "male" => 0,
        "female" => 1,
        _ => return None,
    };
    match metric {
        "weight" => Some(&WEIGHT[sex]),
        "height" => Some(&HEIGHT[sex]),
        "head" => Some(&HEAD[sex]),
        _ => None,
    }
}

const WEIGHT_MALE: PercentileTable = PercentileTable {
    p5: [2.603994, 3.566165, 4.522344, 5.240269, 5.797135, 6.244465, 6.611702, 6.922131, 7.19127, 7.431644, 7.651572, 7.857229, 8.052577, 8.239848, 8.421033, 8.597424, 8.770274, 8.939942, 9.107002, 9.27136, 9.434095, 9.595435, 9.755556, 9.914417, 10.07194],
    p50: [3.3464, 4.4709, 5.5675, 6.3762, 7.0023, 7.5105, 7.934, 8.297, 8.6151, 8.9014, 9.1649, 9.4122, 9.6479, 9.8749, 10.0953, 10.3108, 10.5228, 10.7319, 10.9385, 11.143, 11.3462, 11.5486, 11.7504, 11.9514, 12.1515],
    p95: [4.214527, 5.542933, 6.798348, 7.708329, 8.412602, 8.991445, 9.481939, 9.908738, 10.28713, 10.63055, 10.94868, 11.24845, 11.53526, 11.81281, 12.08325, 12.34891, 12.61125, 12.87128, 13.12906, 13.38579, 13.64181, 13.89795, 14.15453, 14.41108, 14.66753],
};

const HEIGHT_MALE: PercentileTable = PercentileTable {
    p5: [46.77032, 51.52262, 55.13442, 58.06652, 60.46344, 62.42946, 64.10314, 65.5934, 66.97163, 68.27886, 69.52286, 70.70738, 71.84023, 72.92816, 73.97491, 74.98384, 75.96033, 76.90533, 77.8221, 78.70973, 79.57106, 80.40724, 81.22133, 82.01447, 82.79087],
    p50: [49.8842, 54.7244, 58.4249, 61.4292, 63.886, 65.9026, 67.6236, 69.1645, 70.5994, 71.9687, 73.2812, 74.5388, 75.7488, 76.9186, 78.0497, 79.1458, 80.2113, 81.2487, 82.2587, 83.2418, 84.1996, 85.1348, 86.0477, 86.941, 87.8161],
    p95: [52.99808, 57.92618, 61.71538, 64.79188, 67.30856, 69.37574, 71.14406, 72.7356, 74.22717, 75.65854, 77.03954, 78.37022, 79.65737, 80.90904, 82.12449, 83.30776, 84.46227, 85.59207, 86.6953, 87.77387, 88.82814, 89.86236, 90.87407, 91.86753, 92.84133],
};

const HEAD_MALE: PercentileTable = PercentileTable {
    p5: [32.37241, 35.35495, 37.19961, 38.56898, 39.66775, 40.57167, 41.32285, 41.95185, 42.48206, 42.93322, 43.3214, 43.65819, 43.95282, 44.21368, 44.44581, 44.65647, 44.84763, 45.02487, 45.18938, 45.34405, 45.4907, 45.62958, 45.76313, 45.89043, 46.01257],
    p50: [34.4618, 37.2759, 39.1285, 40.5135, 41.6317, 42.5576, 43.3306, 43.9803, 44.53, 44.9998, 45.4051, 45.7573, 46.0661, 46.3395, 46.5844, 46.806, 47.0088, 47.1962, 47.3711, 47.5357, 47.6919, 47.8408, 47.9833, 48.1201, 48.2515],
    p95: [36.55119, 39.19685, 41.05739, 42.45802, 43.59565, 44.54353, 45.33835, 46.00875, 46.57794, 47.06638, 47.4888, 47.85641, 48.17938, 48.46532, 48.72299, 48.95553, 49.16997, 49.36753, 49.55282, 49.72735, 49.8931, 50.05202, 50.20347, 50.34977, 50.49043],
};

const WEIGHT_FEMALE: PercentileTable = PercentileTable {
    p5: [2.532145, 3.326209, 4.13172, 4.745935, 5.238858, 5.642267, 5.97888, 6.267836, 6.522061, 6.750018, 6.958886, 7.15483, 7.342376, 7.524538, 7.70313, 7.879566, 8.054179, 8.227652, 8.399952, 8.570832, 8.74076, 8.909946, 9.078906, 9.247632, 9.416516],
    p50: [3.2322, 4.1873, 5.1282, 5.8458, 6.4237, 6.8985, 7.297, 7.6422, 7.9487, 8.2254, 8.48, 8.7192, 8.9481, 9.1699, 9.387, 9.6008, 9.8124, 10.0226, 10.2315, 10.4393, 10.6464, 10.8534, 11.0608, 11.2688, 11.4775],
    p95: [4.040959, 5.225436, 6.337067, 7.188096, 7.87815, 8.449225, 8.93289, 9.356859, 9.737639, 10.08429, 10.4049, 10.7067, 10.99531, 11.27401, 11.54612, 11.81285, 12.07652, 12.33814, 12.59804, 12.85712, 13.11573, 13.37511, 13.6357, 13.89801, 14.16181],
};

const HEIGHT_FEMALE: PercentileTable = PercentileTable {
    p5: [46.08383, 50.4728, 53.71811, 56.34038, 58.52969, 60.38286, 62.00319, 63.47888, 64.85973, 66.16996, 67.42304, 68.62467, 69.77953, 70.89228, 71.96683, 73.00432, 74.00908, 74.98475, 75.93146, 76.8524, 77.74783, 78.62035, 79.47174, 80.3, 81.10777],
    p50: [49.1477, 53.6872, 57.0673, 59.8029, 62.0899, 64.0301, 65.7311, 67.2873, 68.7498, 70.1435, 71.4818, 72.771, 74.015, 75.2176, 76.3817, 77.5099, 78.6055, 79.671, 80.7079, 81.7182, 82.7036, 83.6654, 84.604, 85.5202, 86.4153],
    p95: [52.21157, 56.9016, 60.41649, 63.26542, 65.65011, 67.67734, 69.45901, 71.09572, 72.63987, 74.11704, 75.54056, 76.91733, 78.25047, 79.54292, 80.79657, 82.01548, 83.20192, 84.35725, 85.48434, 86.584, 87.65937, 88.71045, 89.73626, 90.7404, 91.72283],
};

const HEAD_FEMALE: PercentileTable = PercentileTable {
    p5: [31.93054, 34.61666, 36.25882, 37.49099, 38.49974, 39.34362, 40.05675, 40.66274, 41.18218, 41.62897, 42.01724, 42.35869, 42.66112, 42.93188, 43.17594, 43.39772, 43.60252, 43.79225, 43.97043, 44.13856, 44.2992, 44.45359, 44.60287, 44.74733, 44.88734],
    p50: [33.8787, 36.5463, 38.2521, 39.5328, 40.5817, 41.459, 42.1995, 42.829, 43.3671, 43.83, 44.2319, 44.5844, 44.8965, 45.1752, 45.4265, 45.6551, 45.865, 46.0598, 46.2424, 46.4152, 46.5801, 46.7384, 46.8913, 47.0391, 47.1822],
    p95: [35.82686, 38.47594, 40.24538, 41.57461, 42.66366, 43.57438, 44.34225, 44.99526, 45.55202, 46.03103, 46.44656, 46.81011, 47.13188, 47.41852, 47.67706, 47.91248, 48.12748, 48.32735, 48.51437, 48.69184, 48.861, 49.02321, 49.17973, 49.33087, 49.47706],
};

const WEIGHT: [PercentileTable; 2] = [WEIGHT_MALE, WEIGHT_FEMALE];
const HEIGHT: [PercentileTable; 2] = [HEIGHT_MALE, HEIGHT_FEMALE];
const HEAD: [PercentileTable; 2] = [HEAD_MALE, HEAD_FEMALE];
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_matches_reference_points_and_bounds() {
        let boys = table("weight", "male").expect("table");
        assert!((boys.value(Percentile::P50, 0.0).unwrap() - 3.3464).abs() < 0.001);
        assert!((boys.value(Percentile::P50, 12.0).unwrap() - 9.9).abs() < 0.5);
        let mid = boys.value(Percentile::P50, 0.5).unwrap();
        assert!(mid > boys.value(Percentile::P50, 0.0).unwrap());
        assert!(mid < boys.value(Percentile::P50, 1.0).unwrap());
        assert!(boys.value(Percentile::P50, 24.0).is_some());
        assert!(boys.value(Percentile::P50, 24.1).is_none());
        assert!(boys.value(Percentile::P50, -0.1).is_none());
        assert!(table("weight", "other").is_none());
        assert!(table("bmi", "male").is_none());
    }

    #[test]
    fn estimate_interpolates_and_marks_open_bands() {
        let boys = table("weight", "male").expect("table");
        let p5 = boys.value(Percentile::P5, 6.0).unwrap();
        let p50 = boys.value(Percentile::P50, 6.0).unwrap();
        let p95 = boys.value(Percentile::P95, 6.0).unwrap();
        let below = estimate("weight", "male", 6.0, p5 - 0.5).unwrap();
        assert_eq!(below.band, EstimateBand::Below5);
        let mid = estimate("weight", "male", 6.0, p50).unwrap();
        assert_eq!(mid.band, EstimateBand::Between5And50);
        assert!((mid.percentile - 50.0).abs() < 0.01);
        let above_mid = estimate("weight", "male", 6.0, (p50 + p95) / 2.0).unwrap();
        assert_eq!(above_mid.band, EstimateBand::Between50And95);
        assert!((above_mid.percentile - 72.5).abs() < 1.0);
        let high = estimate("weight", "male", 6.0, p95 + 0.5).unwrap();
        assert_eq!(high.band, EstimateBand::Above95);
        assert!(estimate("weight", "male", 25.0, p50).is_none());
        assert!(estimate("bmi", "male", 6.0, p50).is_none());
        assert!(estimate("weight", "other", 6.0, p50).is_none());
    }

    #[test]
    fn age_months_handles_birth_and_later_dates() {
        use chrono::NaiveDate;
        let birth = NaiveDate::from_ymd_opt(2025, 1, 15).unwrap();
        let at = NaiveDate::from_ymd_opt(2025, 4, 15).unwrap();
        let months = age_months_at(birth, at);
        assert!(months > 2.8 && months < 3.1, "{months}");
        assert!(age_months_at(birth, birth) == 0.0);
    }

    #[test]
    fn percentile_order_is_monotonic() {
        for sex in ["male", "female"] {
            for metric in ["weight", "height", "head"] {
                let t = table(metric, sex).unwrap();
                for age in [0.0, 6.5, 12.0, 24.0] {
                    assert!(t.value(Percentile::P5, age).unwrap() < t.value(Percentile::P50, age).unwrap());
                    assert!(t.value(Percentile::P50, age).unwrap() < t.value(Percentile::P95, age).unwrap());
                }
            }
        }
    }
}


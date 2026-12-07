//! Compression bomb protection to prevent memory exhaustion attacks.
//!
//! This module provides [`CompressionBombProtector`] and [`CompressionBombDetector`] for
//! detecting and preventing decompression attacks. The streaming ratio, size, and depth guards
//! are fully implemented and tested, but currently have no production entry point wired into
//! this codebase's HTTP/WebSocket layers. See [`crate::compression::secure::SecureCompressor`]
//! for the protected decompression methods that are defined but not yet called from the public API.

use crate::Result;
use std::io::Read;
use thiserror::Error;

/// Errors related to compression bomb detection
#[derive(Error, Debug, Clone)]
#[non_exhaustive]
pub enum CompressionBombError {
    /// Decompressed/compressed ratio exceeded the configured maximum.
    #[error("Compression ratio exceeded: {ratio:.2}x > {max_ratio:.2}x")]
    RatioExceeded {
        /// Observed compression ratio.
        ratio: f64,
        /// Configured maximum ratio.
        max_ratio: f64,
    },

    /// Decompressed payload exceeded the configured maximum size.
    #[error("Decompressed size exceeded: {size} bytes > {max_size} bytes")]
    SizeExceeded {
        /// Observed decompressed size in bytes.
        size: usize,
        /// Configured maximum size in bytes.
        max_size: usize,
    },

    /// Compressed input exceeded the configured maximum size.
    #[error("Compressed size exceeded: {size} bytes > {max_size} bytes")]
    CompressedSizeExceeded {
        /// Observed compressed size in bytes.
        size: usize,
        /// Configured maximum compressed size in bytes.
        max_size: usize,
    },

    /// Nested compression depth exceeded the configured maximum.
    #[error("Compression depth exceeded: {depth} > {max_depth}")]
    DepthExceeded {
        /// Observed compression depth.
        depth: usize,
        /// Configured maximum depth.
        max_depth: usize,
    },
}

impl CompressionBombError {
    /// Name of the limit that tripped, for messages that must not repeat this error's text.
    pub(crate) fn limit_name(&self) -> &'static str {
        match self {
            Self::RatioExceeded { .. } => "ratio",
            Self::SizeExceeded { .. } => "decompressed size",
            Self::CompressedSizeExceeded { .. } => "compressed size",
            Self::DepthExceeded { .. } => "nesting depth",
        }
    }
}

/// Upper bound on `decompressed_size / compressed_size`: a finite number of at least `1.0`.
///
/// A raw `f64` would let `NaN` or infinity silently disable the ratio check, and a bound below
/// `1.0` would reject verbatim data; neither can be built, also not through deserialization.
///
/// # Examples
///
/// ```
/// use pjson_rs::security::compression_bomb::CompressionRatio;
///
/// assert_eq!(CompressionRatio::new(20.0)?.get(), 20.0);
/// assert!(CompressionRatio::new(f64::NAN).is_err());
/// # Ok::<(), pjson_rs::security::compression_bomb::InvalidCompressionRatio>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct CompressionRatio(f64);

impl CompressionRatio {
    // 300x is permissive enough for real brotli on repetitive JSON (200x+ ratios are normal)
    // while still blocking realistic compression bombs.
    const DEFAULT: Self = Self(300.0);
    const HIGH_SECURITY: Self = Self(20.0);
    const LOW_MEMORY: Self = Self(50.0);
    const HIGH_THROUGHPUT: Self = Self(1000.0);

    /// Validates a ratio limit.
    ///
    /// # Errors
    ///
    /// [`InvalidCompressionRatio`] unless `value` is finite and at least `1.0`.
    pub const fn new(value: f64) -> std::result::Result<Self, InvalidCompressionRatio> {
        if value.is_finite() && value >= 1.0 {
            Ok(Self(value))
        } else {
            Err(InvalidCompressionRatio(value))
        }
    }

    /// The limit as a number.
    pub const fn get(self) -> f64 {
        self.0
    }

    /// The single ratio rule shared by compression and decompression, so both agree.
    fn check(
        self,
        compressed_size: usize,
        decompressed_size: usize,
    ) -> std::result::Result<(), CompressionBombError> {
        if compressed_size == 0 {
            return Ok(());
        }
        let ratio = decompressed_size as f64 / compressed_size as f64;
        if ratio > self.0 {
            return Err(CompressionBombError::RatioExceeded {
                ratio,
                max_ratio: self.0,
            });
        }
        Ok(())
    }
}

impl TryFrom<f64> for CompressionRatio {
    type Error = InvalidCompressionRatio;

    fn try_from(value: f64) -> std::result::Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<CompressionRatio> for f64 {
    fn from(ratio: CompressionRatio) -> Self {
        ratio.0
    }
}

/// A value that cannot serve as a [`CompressionRatio`].
#[derive(Error, Debug, Clone, Copy, PartialEq)]
#[error("compression ratio limit must be finite and at least 1.0, got {0}")]
pub struct InvalidCompressionRatio(f64);

/// Configuration for compression bomb protection.
///
/// `max_ratio` is a security parameter: it limits how much the decompressed output may exceed
/// the compressed input. Legitimate high-compression workloads (e.g., repetitive JSON with
/// brotli) can exceed 200x; increase this field if you see false positives. Default is 300.0
/// which is permissive enough for real brotli/gzip workloads while still catching true bombs.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CompressionBombConfig {
    /// Maximum allowed compression ratio (decompressed_size / compressed_size).
    /// This is a security parameter — see struct-level note.
    pub max_ratio: CompressionRatio,
    /// Maximum allowed decompressed size in bytes.
    pub max_decompressed_size: usize,
    /// Maximum compressed input size in bytes. Reject inputs larger than this before decoding.
    /// Defaults to 100 MiB. This is separate from `max_decompressed_size` — a legitimately
    /// small compressed payload is expected to be far less than the decompressed limit.
    pub max_compressed_size: usize,
    /// Maximum nested compression levels.
    pub max_compression_depth: usize,
    /// Check interval - how often to check during decompression.
    pub check_interval_bytes: usize,
}

impl Default for CompressionBombConfig {
    fn default() -> Self {
        Self {
            max_ratio: CompressionRatio::DEFAULT,
            max_decompressed_size: 100 * 1024 * 1024, // 100 MiB
            max_compressed_size: 100 * 1024 * 1024,   // 100 MiB
            max_compression_depth: 3,
            check_interval_bytes: 64 * 1024, // Check every 64 KiB
        }
    }
}

impl CompressionBombConfig {
    /// Configuration for high-security environments.
    pub fn high_security() -> Self {
        Self {
            max_ratio: CompressionRatio::HIGH_SECURITY,
            max_decompressed_size: 10 * 1024 * 1024, // 10 MiB
            max_compressed_size: 10 * 1024 * 1024,   // 10 MiB
            max_compression_depth: 2,
            check_interval_bytes: 32 * 1024, // Check every 32 KiB
        }
    }

    /// Configuration for low-memory environments.
    pub fn low_memory() -> Self {
        Self {
            max_ratio: CompressionRatio::LOW_MEMORY,
            max_decompressed_size: 5 * 1024 * 1024, // 5 MiB
            max_compressed_size: 5 * 1024 * 1024,   // 5 MiB
            max_compression_depth: 2,
            check_interval_bytes: 16 * 1024, // Check every 16 KiB
        }
    }

    /// Configuration for high-throughput environments.
    pub fn high_throughput() -> Self {
        Self {
            max_ratio: CompressionRatio::HIGH_THROUGHPUT,
            max_decompressed_size: 500 * 1024 * 1024, // 500 MiB
            max_compressed_size: 500 * 1024 * 1024,   // 500 MiB
            max_compression_depth: 5,
            check_interval_bytes: 128 * 1024, // Check every 128 KiB
        }
    }
}

/// Protected reader that monitors decompression ratios and sizes
#[derive(Debug)]
pub struct CompressionBombProtector<R: Read> {
    inner: R,
    config: CompressionBombConfig,
    compressed_size: usize,
    decompressed_size: usize,
    bytes_since_check: usize,
    compression_depth: usize,
}

impl<R: Read> CompressionBombProtector<R> {
    /// Create new protector with given reader and configuration
    pub fn new(inner: R, config: CompressionBombConfig, compressed_size: usize) -> Self {
        Self {
            inner,
            config,
            compressed_size,
            decompressed_size: 0,
            bytes_since_check: 0,
            compression_depth: 0,
        }
    }

    /// Create new protector with nested compression tracking
    pub fn with_depth(
        inner: R,
        config: CompressionBombConfig,
        compressed_size: usize,
        depth: usize,
    ) -> Result<Self> {
        if depth > config.max_compression_depth {
            return Err(CompressionBombError::DepthExceeded {
                depth,
                max_depth: config.max_compression_depth,
            }
            .into());
        }

        Ok(Self {
            inner,
            config,
            compressed_size,
            decompressed_size: 0,
            bytes_since_check: 0,
            compression_depth: depth,
        })
    }

    /// Check current compression ratio and size limits
    fn check_limits(&self) -> std::result::Result<(), CompressionBombError> {
        // Check decompressed size limit
        if self.decompressed_size > self.config.max_decompressed_size {
            return Err(CompressionBombError::SizeExceeded {
                size: self.decompressed_size,
                max_size: self.config.max_decompressed_size,
            });
        }

        self.config
            .max_ratio
            .check(self.compressed_size, self.decompressed_size)
    }

    /// Get current compression statistics
    pub fn stats(&self) -> CompressionStats {
        let ratio = if self.compressed_size > 0 {
            self.decompressed_size as f64 / self.compressed_size as f64
        } else {
            0.0
        };

        CompressionStats {
            compressed_size: self.compressed_size,
            decompressed_size: self.decompressed_size,
            ratio,
            compression_depth: self.compression_depth,
        }
    }

    /// Get inner reader
    pub fn into_inner(self) -> R {
        self.inner
    }
}

impl<R: Read> Read for CompressionBombProtector<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let bytes_read = self.inner.read(buf)?;

        self.decompressed_size += bytes_read;
        self.bytes_since_check += bytes_read;

        // Check limits periodically
        if self.bytes_since_check >= self.config.check_interval_bytes {
            if let Err(e) = self.check_limits() {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, e));
            }
            self.bytes_since_check = 0;
        }

        Ok(bytes_read)
    }
}

/// Compression statistics for monitoring
#[derive(Debug, Clone)]
pub struct CompressionStats {
    /// Observed size of compressed input, in bytes.
    pub compressed_size: usize,
    /// Total bytes produced by decompression so far.
    pub decompressed_size: usize,
    /// Current `decompressed_size / compressed_size` ratio.
    pub ratio: f64,
    /// Nested compression depth applied to the protected reader.
    pub compression_depth: usize,
}

/// High-level compression bomb detector
pub struct CompressionBombDetector {
    config: CompressionBombConfig,
}

impl Default for CompressionBombDetector {
    fn default() -> Self {
        Self::new(CompressionBombConfig::default())
    }
}

impl CompressionBombDetector {
    /// Create new detector with configuration
    pub fn new(config: CompressionBombConfig) -> Self {
        Self { config }
    }

    /// Validate compressed input size before decompression.
    ///
    /// Rejects inputs whose compressed size exceeds `max_compressed_size`. This guards against
    /// oversized inputs before any decoding begins. It does NOT compare against
    /// `max_decompressed_size` — decompressed output is monitored by [`CompressionBombProtector`]
    /// during streaming.
    pub fn validate_pre_decompression(&self, compressed_size: usize) -> Result<()> {
        Ok(self.check_compressed_size(compressed_size)?)
    }

    /// Bound the uncompressed input of a compression by `max_decompressed_size`.
    pub(crate) fn check_input_size(
        &self,
        input_size: usize,
    ) -> std::result::Result<(), CompressionBombError> {
        if input_size > self.config.max_decompressed_size {
            return Err(CompressionBombError::SizeExceeded {
                size: input_size,
                max_size: self.config.max_decompressed_size,
            });
        }
        Ok(())
    }

    /// Typed form of [`validate_pre_decompression`](Self::validate_pre_decompression).
    pub(crate) fn check_compressed_size(
        &self,
        compressed_size: usize,
    ) -> std::result::Result<(), CompressionBombError> {
        if compressed_size > self.config.max_compressed_size {
            return Err(CompressionBombError::CompressedSizeExceeded {
                size: compressed_size,
                max_size: self.config.max_compressed_size,
            });
        }
        Ok(())
    }

    /// Bound `decompressed_size / compressed_size` by `max_ratio`.
    pub(crate) fn check_ratio(
        &self,
        compressed_size: usize,
        decompressed_size: usize,
    ) -> std::result::Result<(), CompressionBombError> {
        self.config
            .max_ratio
            .check(compressed_size, decompressed_size)
    }

    /// Create protected reader for safe decompression
    pub fn protect_reader<R: Read>(
        &self,
        reader: R,
        compressed_size: usize,
    ) -> CompressionBombProtector<R> {
        CompressionBombProtector::new(reader, self.config.clone(), compressed_size)
    }

    /// Create protected reader with compression depth tracking
    pub fn protect_nested_reader<R: Read>(
        &self,
        reader: R,
        compressed_size: usize,
        depth: usize,
    ) -> Result<CompressionBombProtector<R>> {
        CompressionBombProtector::with_depth(reader, self.config.clone(), compressed_size, depth)
    }

    /// Validate decompression result after completion
    pub fn validate_result(&self, compressed_size: usize, decompressed_size: usize) -> Result<()> {
        if decompressed_size > self.config.max_decompressed_size {
            return Err(CompressionBombError::SizeExceeded {
                size: decompressed_size,
                max_size: self.config.max_decompressed_size,
            }
            .into());
        }

        Ok(self.check_ratio(compressed_size, decompressed_size)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use core::assert_matches;
    use std::io::Cursor;

    fn ratio(value: f64) -> CompressionRatio {
        CompressionRatio::new(value).unwrap()
    }

    #[test]
    fn test_compression_bomb_config() {
        let config = CompressionBombConfig::default();
        assert!(config.max_ratio.get() >= 1.0);
        assert!(config.max_decompressed_size > 0);

        let high_sec = CompressionBombConfig::high_security();
        assert!(high_sec.max_ratio < config.max_ratio);

        let low_mem = CompressionBombConfig::low_memory();
        assert!(low_mem.max_decompressed_size < config.max_decompressed_size);

        let high_throughput = CompressionBombConfig::high_throughput();
        assert!(high_throughput.max_decompressed_size > config.max_decompressed_size);
    }

    #[test]
    fn test_compression_bomb_detector() {
        let detector = CompressionBombDetector::default();

        // Should pass validation for reasonable sizes
        assert!(detector.validate_pre_decompression(1024).is_ok());
        assert!(detector.validate_result(1024, 10 * 1024).is_ok());
    }

    #[test]
    fn test_size_limit_exceeded() {
        let config = CompressionBombConfig {
            max_decompressed_size: 1024,
            ..Default::default()
        };
        let detector = CompressionBombDetector::new(config);

        // Should fail for size exceeding limit
        let result = detector.validate_result(100, 2048);
        assert!(result.is_err());
        assert_matches!(
            result.unwrap_err(),
            Error::CompressionBomb(CompressionBombError::SizeExceeded { .. })
        );
    }

    #[test]
    fn test_ratio_limit_exceeded() {
        let config = CompressionBombConfig {
            max_ratio: ratio(10.0),
            ..Default::default()
        };
        let detector = CompressionBombDetector::new(config);

        // Should fail for ratio exceeding limit (100 -> 2000 = 20x ratio)
        let result = detector.validate_result(100, 2000);
        assert_matches!(
            result.unwrap_err(),
            Error::CompressionBomb(CompressionBombError::RatioExceeded { .. })
        );
    }

    #[test]
    fn test_protected_reader() {
        let data = b"Hello, world! This is test data for compression testing.";
        let cursor = Cursor::new(data.as_slice());

        let config = CompressionBombConfig::default();
        let mut protector = CompressionBombProtector::new(cursor, config, data.len());

        let mut buffer = Vec::new();
        let bytes_read = protector.read_to_end(&mut buffer).unwrap();

        assert_eq!(bytes_read, data.len());
        assert_eq!(buffer.as_slice(), data);

        let stats = protector.stats();
        assert_eq!(stats.compressed_size, data.len());
        assert_eq!(stats.decompressed_size, data.len());
        assert!((stats.ratio - 1.0).abs() < 0.01); // Should be ~1.0 for identical data
    }

    #[test]
    fn test_protected_reader_size_limit() {
        let data = vec![0u8; 2048]; // 2KB of data
        let cursor = Cursor::new(data);

        let config = CompressionBombConfig {
            max_decompressed_size: 1024, // 1KB limit
            check_interval_bytes: 512,   // Check every 512 bytes
            ..Default::default()
        };

        let mut protector = CompressionBombProtector::new(cursor, config, 100); // Simulating high compression

        let mut buffer = vec![0u8; 2048];
        let result = protector.read(&mut buffer);

        // Should either succeed initially or fail on second read
        if result.is_ok() {
            // Try reading more to trigger the limit
            let result2 = protector.read(&mut buffer[512..]);
            assert!(result2.is_err());
        } else {
            // Failed immediately
            assert!(result.is_err());
        }
    }

    #[test]
    fn test_compression_depth_limit() {
        let data = b"test data";
        let cursor = Cursor::new(data.as_slice());

        let config = CompressionBombConfig {
            max_compression_depth: 2,
            ..Default::default()
        };

        // Depth 2 should succeed
        let protector = CompressionBombProtector::with_depth(cursor, config.clone(), data.len(), 2);
        assert!(protector.is_ok());

        // Depth 3 should fail
        let cursor2 = Cursor::new(data.as_slice());
        let result = CompressionBombProtector::with_depth(cursor2, config, data.len(), 3);
        assert!(result.is_err());
    }

    #[test]
    fn test_zero_compressed_size_handling() {
        let detector = CompressionBombDetector::default();

        // Zero compressed size should not cause division by zero
        assert!(detector.validate_result(0, 1024).is_ok());
    }

    #[test]
    fn test_stats_calculation() {
        let data = b"test";
        let cursor = Cursor::new(data.as_slice());

        let protector = CompressionBombProtector::new(cursor, CompressionBombConfig::default(), 2);
        let stats = protector.stats();

        assert_eq!(stats.compressed_size, 2);
        assert_eq!(stats.decompressed_size, 0); // No reads yet
        assert_eq!(stats.ratio, 0.0);
        assert_eq!(stats.compression_depth, 0);
    }

    #[test]
    fn test_stats_with_zero_compressed_size() {
        let data = b"test";
        let cursor = Cursor::new(data.as_slice());

        // Create protector with zero compressed size
        let protector = CompressionBombProtector::new(cursor, CompressionBombConfig::default(), 0);
        let stats = protector.stats();

        assert_eq!(stats.compressed_size, 0);
        assert_eq!(stats.ratio, 0.0); // Should handle division by zero
    }

    #[test]
    fn test_into_inner() {
        let data = b"test data";
        let cursor = Cursor::new(data.as_slice());
        let original_position = cursor.position();

        let protector =
            CompressionBombProtector::new(cursor, CompressionBombConfig::default(), data.len());

        // Extract inner reader
        let inner = protector.into_inner();
        assert_eq!(inner.position(), original_position);
    }

    #[test]
    fn test_protect_nested_reader_success() {
        let detector = CompressionBombDetector::new(CompressionBombConfig {
            max_compression_depth: 3,
            ..Default::default()
        });

        let data = b"nested compression test";
        let cursor = Cursor::new(data.as_slice());

        // Create nested reader at depth 1 (within limit)
        let result = detector.protect_nested_reader(cursor, data.len(), 1);
        assert!(result.is_ok());

        let protector = result.unwrap();
        let stats = protector.stats();
        assert_eq!(stats.compression_depth, 1);
    }

    #[test]
    fn test_protect_nested_reader_depth_exceeded() {
        let detector = CompressionBombDetector::new(CompressionBombConfig {
            max_compression_depth: 2,
            ..Default::default()
        });

        let data = b"nested compression test";
        let cursor = Cursor::new(data.as_slice());

        // Try to create nested reader at depth 3 (exceeds limit)
        let result = detector.protect_nested_reader(cursor, data.len(), 3);
        assert!(result.is_err());

        assert_matches!(
            result.unwrap_err(),
            Error::CompressionBomb(CompressionBombError::DepthExceeded {
                depth: 3,
                max_depth: 2
            })
        );
    }

    #[test]
    fn test_validate_pre_decompression_size_exceeded() {
        let config = CompressionBombConfig {
            max_compressed_size: 1024,
            ..Default::default()
        };
        let detector = CompressionBombDetector::new(config);

        // Compressed input larger than max_compressed_size must be rejected before decoding.
        let result = detector.validate_pre_decompression(2048);
        assert!(result.is_err());

        assert_matches!(
            result.unwrap_err(),
            Error::CompressionBomb(CompressionBombError::CompressedSizeExceeded {
                size: 2048,
                max_size: 1024
            })
        );
    }

    #[test]
    fn test_validate_pre_decompression_success() {
        let detector = CompressionBombDetector::default();

        // Reasonable size should pass
        let result = detector.validate_pre_decompression(1024);
        assert!(result.is_ok());
    }

    #[test]
    fn test_protected_reader_stats_after_read() {
        let data = b"Hello, world!";
        let cursor = Cursor::new(data.as_slice());

        let compressed_size = 5; // Simulating 5 bytes compressed to 13 bytes
        let mut protector = CompressionBombProtector::new(
            cursor,
            CompressionBombConfig::default(),
            compressed_size,
        );

        let mut buffer = Vec::new();
        protector.read_to_end(&mut buffer).unwrap();

        let stats = protector.stats();
        assert_eq!(stats.compressed_size, compressed_size);
        assert_eq!(stats.decompressed_size, data.len());

        let expected_ratio = data.len() as f64 / compressed_size as f64;
        assert!((stats.ratio - expected_ratio).abs() < 0.01);
    }

    #[test]
    fn test_compression_bomb_error_display() {
        let ratio_err = CompressionBombError::RatioExceeded {
            ratio: 150.5,
            max_ratio: 100.0,
        };
        assert!(ratio_err.to_string().contains("150.5"));
        assert!(ratio_err.to_string().contains("100.0"));

        let size_err = CompressionBombError::SizeExceeded {
            size: 2048,
            max_size: 1024,
        };
        assert!(size_err.to_string().contains("2048"));
        assert!(size_err.to_string().contains("1024"));

        let depth_err = CompressionBombError::DepthExceeded {
            depth: 5,
            max_depth: 3,
        };
        assert!(depth_err.to_string().contains("5"));
        assert!(depth_err.to_string().contains("3"));
    }

    #[test]
    fn test_detector_default() {
        let detector1 = CompressionBombDetector::default();
        let detector2 = CompressionBombDetector::new(CompressionBombConfig::default());

        // Both should have same configuration values
        assert_eq!(detector1.config.max_ratio, detector2.config.max_ratio);
        assert_eq!(
            detector1.config.max_decompressed_size,
            detector2.config.max_decompressed_size
        );
    }

    #[test]
    fn test_slow_drip_decompression_bomb() {
        // Simulate a slow-drip attack: many small expansions that sum to a large total
        let config = CompressionBombConfig {
            max_decompressed_size: 10_000,
            check_interval_bytes: 1000, // Check every 1KB
            ..Default::default()
        };

        // Create 15KB of data (exceeds 10KB limit)
        let data = vec![0u8; 15_000];
        let cursor = Cursor::new(data);

        let mut protector = CompressionBombProtector::new(cursor, config, 100);

        let mut buffer = [0u8; 1024];
        let mut total_read = 0;
        let mut detected = false;

        // Read in small chunks until bomb detected
        loop {
            match protector.read(&mut buffer) {
                Ok(0) => break, // EOF
                Ok(n) => {
                    total_read += n;
                }
                Err(e) => {
                    // Should detect bomb before all data is read
                    let bomb = e
                        .get_ref()
                        .and_then(|inner| inner.downcast_ref::<CompressionBombError>());
                    assert_matches!(
                        bomb,
                        Some(CompressionBombError::SizeExceeded { .. }),
                        "Expected size limit error, got: {e}"
                    );
                    detected = true;
                    break;
                }
            }
        }

        assert!(detected, "Slow-drip bomb should be detected");
        assert!(total_read < 15_000, "Should not read all data");
    }

    #[test]
    fn test_integer_overflow_protection_in_ratio() {
        let detector = CompressionBombDetector::default();

        // Try extreme values that could cause overflow
        let result = detector.validate_result(1, usize::MAX);
        assert!(result.is_err());
    }

    #[test]
    fn test_integer_overflow_protection_in_size() {
        let config = CompressionBombConfig {
            max_decompressed_size: usize::MAX - 1,
            ..Default::default()
        };
        let detector = CompressionBombDetector::new(config);

        // Should reject at MAX
        let result = detector.validate_result(100, usize::MAX);
        assert!(result.is_err());
    }

    #[test]
    fn test_boundary_max_decompressed_size() {
        let max_size = 10_000;
        let config = CompressionBombConfig {
            max_decompressed_size: max_size,
            ..Default::default()
        };
        let detector = CompressionBombDetector::new(config);

        // Exactly at limit should pass
        assert!(detector.validate_result(100, max_size).is_ok());

        // One byte over should fail
        assert!(detector.validate_result(100, max_size + 1).is_err());
    }

    #[test]
    fn test_boundary_max_ratio() {
        let max_ratio = 50.0;
        let config = CompressionBombConfig {
            max_ratio: ratio(max_ratio),
            ..Default::default()
        };
        let detector = CompressionBombDetector::new(config);

        let compressed = 100;
        let at_limit = (compressed as f64 * max_ratio) as usize;

        // At limit should pass
        assert!(detector.validate_result(compressed, at_limit).is_ok());

        // Just over limit should fail
        assert!(
            detector
                .validate_result(compressed, at_limit + 100)
                .is_err()
        );
    }

    #[test]
    fn test_boundary_max_compression_depth() {
        let max_depth = 5;
        let config = CompressionBombConfig {
            max_compression_depth: max_depth,
            ..Default::default()
        };

        let data = b"test";
        let cursor = Cursor::new(data.as_slice());

        // At limit should succeed
        let result =
            CompressionBombProtector::with_depth(cursor, config.clone(), data.len(), max_depth);
        assert!(result.is_ok());

        // Over limit should fail
        let cursor2 = Cursor::new(data.as_slice());
        let result2 =
            CompressionBombProtector::with_depth(cursor2, config, data.len(), max_depth + 1);
        assert!(result2.is_err());
    }

    #[test]
    fn test_nested_compression_attack_simulation() {
        // Simulate nested compression: each layer expands the data
        let detector = CompressionBombDetector::new(CompressionBombConfig {
            max_compression_depth: 2,
            max_decompressed_size: 10_000,
            ..Default::default()
        });

        // Layer 1: 100 bytes compressed
        let layer1_data = vec![0u8; 1000]; // Expands to 1KB
        let cursor1 = Cursor::new(layer1_data.clone());

        let protector1 = detector.protect_nested_reader(cursor1, 100, 1);
        assert!(protector1.is_ok());

        // Layer 2: Within limit
        let cursor2 = Cursor::new(layer1_data.clone());
        let protector2 = detector.protect_nested_reader(cursor2, 100, 2);
        assert!(protector2.is_ok());

        // Layer 3: Exceeds depth limit
        let cursor3 = Cursor::new(layer1_data);
        let protector3 = detector.protect_nested_reader(cursor3, 100, 3);
        assert!(protector3.is_err());
    }

    #[test]
    fn test_check_limits_called_at_intervals() {
        let check_interval = 100;
        let config = CompressionBombConfig {
            max_decompressed_size: 500,
            check_interval_bytes: check_interval,
            max_ratio: ratio(10.0),
            ..Default::default()
        };

        // Create data that will exceed limits after multiple reads
        let data = vec![0u8; 600];
        let cursor = Cursor::new(data);

        let mut protector = CompressionBombProtector::new(cursor, config, 10); // High compression ratio

        let mut buffer = [0u8; 50]; // Read in small chunks
        let mut total_read = 0;
        let mut error_occurred = false;

        loop {
            match protector.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    total_read += n;
                    // Check should trigger every check_interval bytes
                    if total_read > 500 {
                        // Should have failed by now
                        break;
                    }
                }
                Err(_) => {
                    error_occurred = true;
                    break;
                }
            }
        }

        assert!(error_occurred, "Should detect bomb during periodic checks");
    }

    #[test]
    fn test_ratio_calculation_with_large_numbers() {
        let detector = CompressionBombDetector::new(CompressionBombConfig {
            max_ratio: ratio(100.0),
            ..Default::default()
        });

        // Large numbers that are still within ratio
        let compressed = 1_000_000;
        let decompressed = 50_000_000; // 50x ratio

        assert!(detector.validate_result(compressed, decompressed).is_ok());

        // Exceeds ratio (150x)
        let decompressed_bad = 150_000_000;
        assert!(
            detector
                .validate_result(compressed, decompressed_bad)
                .is_err()
        );
    }

    #[test]
    fn test_protected_reader_multiple_small_reads() {
        // Test that protection works across many small read operations
        let data = vec![1u8; 5000];
        let cursor = Cursor::new(data);

        let config = CompressionBombConfig {
            max_decompressed_size: 10_000,
            check_interval_bytes: 1000,
            ..Default::default()
        };

        let mut protector = CompressionBombProtector::new(cursor, config, 5000);

        // Read in very small increments
        let mut buffer = [0u8; 10];
        let mut total = 0;

        while let Ok(n) = protector.read(&mut buffer) {
            if n == 0 {
                break;
            }
            total += n;
        }

        assert_eq!(total, 5000);
        let stats = protector.stats();
        assert_eq!(stats.decompressed_size, 5000);
    }

    #[test]
    fn test_error_on_exact_check_interval_boundary() {
        let check_interval = 1000;
        let config = CompressionBombConfig {
            max_decompressed_size: 1500,
            check_interval_bytes: check_interval,
            ..Default::default()
        };

        // Data that exceeds limit at exactly the check interval
        let data = vec![0u8; 2000];
        let cursor = Cursor::new(data);

        let mut protector = CompressionBombProtector::new(cursor, config, 100);

        let mut buffer = [0u8; 1000]; // Read exactly check_interval bytes
        let mut detected = false;

        loop {
            match protector.read(&mut buffer) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => {
                    detected = true;
                    break;
                }
            }
        }

        assert!(detected);
    }

    #[test]
    fn test_config_serialization_roundtrip() {
        let config = CompressionBombConfig {
            max_ratio: ratio(123.45),
            max_decompressed_size: 999_888,
            max_compressed_size: 512_000,
            max_compression_depth: 7,
            check_interval_bytes: 16_384,
        };

        // Serialize to JSON
        let json = serde_json::to_string(&config).unwrap();

        // Deserialize back
        let deserialized: CompressionBombConfig = serde_json::from_str(&json).unwrap();

        assert_eq!(config.max_ratio, deserialized.max_ratio);
        assert_eq!(
            config.max_decompressed_size,
            deserialized.max_decompressed_size
        );
        assert_eq!(
            config.max_compression_depth,
            deserialized.max_compression_depth
        );
        assert_eq!(
            config.check_interval_bytes,
            deserialized.check_interval_bytes
        );
    }

    #[test]
    fn test_all_preset_configs() {
        // Ensure all preset configurations are valid and ordered correctly
        let default_cfg = CompressionBombConfig::default();
        let high_sec = CompressionBombConfig::high_security();
        let low_mem = CompressionBombConfig::low_memory();
        let high_throughput = CompressionBombConfig::high_throughput();

        // High security should be strictest
        assert!(high_sec.max_ratio < default_cfg.max_ratio);
        assert!(high_sec.max_decompressed_size < default_cfg.max_decompressed_size);

        // Low memory should limit size
        assert!(low_mem.max_decompressed_size < default_cfg.max_decompressed_size);

        // High throughput should be most permissive
        assert!(high_throughput.max_ratio > default_cfg.max_ratio);
        assert!(high_throughput.max_decompressed_size > default_cfg.max_decompressed_size);
    }

    #[test]
    fn test_protect_reader_basic_usage() {
        let detector = CompressionBombDetector::default();
        let data = b"test data for protect_reader";
        let cursor = Cursor::new(data.as_slice());

        let mut protector = detector.protect_reader(cursor, data.len());

        let mut buffer = Vec::new();
        let bytes_read = protector.read_to_end(&mut buffer).unwrap();

        assert_eq!(bytes_read, data.len());
        assert_eq!(buffer.as_slice(), data);

        let stats = protector.stats();
        assert_eq!(stats.compressed_size, data.len());
        assert_eq!(stats.decompressed_size, data.len());
    }

    #[test]
    fn test_protect_reader_with_size_limit() {
        let config = CompressionBombConfig {
            max_decompressed_size: 500,
            check_interval_bytes: 100,
            ..Default::default()
        };
        let detector = CompressionBombDetector::new(config);

        let data = vec![0u8; 1000];
        let cursor = Cursor::new(data);

        let mut protector = detector.protect_reader(cursor, 50);

        let mut buffer = [0u8; 200];
        let mut error_occurred = false;

        loop {
            match protector.read(&mut buffer) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => {
                    error_occurred = true;
                    break;
                }
            }
        }

        assert!(error_occurred, "protect_reader should detect size limit");
    }

    struct FailingReader {
        fail_after: usize,
        bytes_read: usize,
    }

    impl FailingReader {
        fn new(fail_after: usize) -> Self {
            Self {
                fail_after,
                bytes_read: 0,
            }
        }
    }

    impl Read for FailingReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.bytes_read >= self.fail_after {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "simulated read failure",
                ));
            }
            let to_read = std::cmp::min(buf.len(), self.fail_after - self.bytes_read);
            for b in buf.iter_mut().take(to_read) {
                *b = 0;
            }
            self.bytes_read += to_read;
            Ok(to_read)
        }
    }

    #[test]
    fn test_inner_reader_error_propagation() {
        let failing_reader = FailingReader::new(50);
        let config = CompressionBombConfig::default();
        let mut protector = CompressionBombProtector::new(failing_reader, config, 100);

        let mut buffer = [0u8; 100];

        let result1 = protector.read(&mut buffer);
        assert!(result1.is_ok());
        assert_eq!(result1.unwrap(), 50);

        let result2 = protector.read(&mut buffer);
        assert!(result2.is_err());
        let err = result2.unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::BrokenPipe);
        assert!(err.to_string().contains("simulated read failure"));
    }

    #[test]
    fn test_check_limits_with_zero_compressed_size_and_data_read() {
        let config = CompressionBombConfig {
            max_decompressed_size: 1000,
            check_interval_bytes: 50,
            ..Default::default()
        };

        let data = vec![0u8; 100];
        let cursor = Cursor::new(data);

        let mut protector = CompressionBombProtector::new(cursor, config, 0);

        let mut buffer = [0u8; 60];

        let result = protector.read(&mut buffer);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), 60);

        let stats = protector.stats();
        assert_eq!(stats.compressed_size, 0);
        assert_eq!(stats.decompressed_size, 60);
        assert_eq!(stats.ratio, 0.0);
    }

    #[test]
    fn test_check_limits_ratio_ok_branch() {
        let config = CompressionBombConfig {
            max_ratio: ratio(100.0),
            max_decompressed_size: 10_000,
            check_interval_bytes: 50,
            ..Default::default()
        };

        let data = vec![0u8; 100];
        let cursor = Cursor::new(data);

        let mut protector = CompressionBombProtector::new(cursor, config, 50);

        let mut buffer = [0u8; 60];

        let result = protector.read(&mut buffer);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), 60);

        let stats = protector.stats();
        assert_eq!(stats.decompressed_size, 60);
        assert!((stats.ratio - 1.2).abs() < 0.01);
    }
}

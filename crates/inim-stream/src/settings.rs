//! The numbers of a plane (spec §7.11, "Limits and settings").

use std::sync::Arc;
use std::time::Duration;

use quinn_proto::{AckFrequencyConfig, TransportConfig};

use crate::ceiling::{Budget, CeilingConfig, Valve};
use crate::congestion::Congestion;

/// The numbers of spec §7.11. `Default` is what it says.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Bytes of a full packet; there is no search for a larger one.
    pub packet: u16,
    pub congestion: Congestion,
    /// Bytes in flight to the contact.
    pub flight: u64,
    /// Packets in flight at the start of a connection.
    pub first_window: u16,
    /// Streams the contact may have open in a connection.
    pub streams: u16,
    /// Bytes received and not read yet: of a stream, of a connection. The
    /// second is also what a connection holds of what it has to send.
    pub stream_buffer: u32,
    pub buffer: u32,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            packet: 1773,
            congestion: Congestion::default(),
            flight: 256 << 10,
            first_window: 32,
            streams: 64,
            stream_buffer: 1 << 20,
            buffer: 4 << 20,
        }
    }
}

impl Settings {
    pub(crate) fn transport(&self, lane: &Arc<Budget>, valve: &Arc<Valve>) -> Arc<TransportConfig> {
        let mut acks = AckFrequencyConfig::default();
        acks.ack_eliciting_threshold(10u32.into())
            .max_ack_delay(Some(Duration::from_millis(200)))
            .reordering_threshold(15u32.into());
        let first = u64::from(self.first_window) * u64::from(self.packet);
        let mut c = TransportConfig::default();
        c.initial_mtu(self.packet)
            .min_mtu(self.packet)
            .mtu_discovery_config(None)
            .enable_segmentation_offload(false)
            .initial_rtt(Duration::from_millis(1500))
            .packet_threshold(64)
            .time_threshold(1.5)
            .ack_frequency_config(Some(acks))
            .max_concurrent_bidi_streams(u32::from(self.streams).into())
            .max_concurrent_uni_streams(0u32.into())
            .stream_receive_window(self.stream_buffer.into())
            .receive_window(self.buffer.into())
            .send_window(self.buffer.into())
            .datagram_receive_buffer_size(None)
            .allow_spin(false)
            // both are this plane's: see `Link::due`
            .max_idle_timeout(None)
            .keep_alive_interval(None)
            .congestion_controller_factory(Arc::new(CeilingConfig {
                inner: self.congestion.factory(first),
                most: self.flight,
                lane: lane.clone(),
                valve: valve.clone(),
            }));
        Arc::new(c)
    }
}

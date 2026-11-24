//! mDNS advertisement per PROTOCOL.md.
//!
//! PROTOCOL.md Discovery section:
//! - "mDNS service `_padly._udp` with TXT `id=<pc_id>`"
//!
//! Advertises the receiver on local interfaces, updating whenever interface addresses change.

use mdns_sd::{ServiceDaemon, ServiceInfo};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use tokio::sync::Mutex;

pub const MDNS_SERVICE_TYPE: &str = "_padly._udp.local.";

pub struct MdnsService {
    daemon: ServiceDaemon,
    registered_fullname: Arc<Mutex<Option<String>>>,
}

impl MdnsService {
    pub fn new() -> Result<Self, mdns_sd::Error> {
        let daemon = ServiceDaemon::new()?;
        Ok(Self {
            daemon,
            registered_fullname: Arc::new(Mutex::new(None)),
        })
    }

    /// Registers or updates the mDNS advertisement.
    pub async fn advertise(
        &self,
        pc_id: &str,
        pc_name: &str,
        ip: IpAddr,
        udp_port: u16,
    ) -> Result<(), mdns_sd::Error> {
        self.unregister().await;

        let host_name = format!("{}.local.", pc_id);
        let mut properties = HashMap::new();
        properties.insert("id".to_string(), pc_id.to_string());

        let service_info = ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            pc_name,
            &host_name,
            ip.to_string(),
            udp_port,
            properties,
        )?;

        let fullname = service_info.get_fullname().to_string();
        self.daemon.register(service_info)?;

        let mut reg = self.registered_fullname.lock().await;
        *reg = Some(fullname);
        tracing::info!(pc_id = pc_id, ip = %ip, port = udp_port, "mDNS service advertised");
        Ok(())
    }

    /// Unregisters any currently published service.
    pub async fn unregister(&self) {
        let mut reg = self.registered_fullname.lock().await;
        if let Some(fullname) = reg.take() {
            let _ = self.daemon.unregister(&fullname);
        }
    }
}

impl Drop for MdnsService {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

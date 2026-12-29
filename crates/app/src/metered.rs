//! Whether the Internet connection is metered (a phone's hotspot, a data plan…).

#[cfg(windows)]
pub fn is_metered() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let ask = || -> windows::core::Result<bool> {
        let cost = NetworkInformation::GetInternetConnectionProfile()?.GetConnectionCost()?;
        let kind = cost.NetworkCostType()?;
        Ok(kind == NetworkCostType::Fixed
            || kind == NetworkCostType::Variable
            || cost.Roaming()?
            || cost.OverDataLimit()?)
    };
    // There is no profile without a connection.
    ask().unwrap_or(false)
}

/// NetworkManager's word for it; `false` where it does not run, or does not know.
#[cfg(not(windows))]
pub fn is_metered() -> bool {
    let answer = ask_network_manager();
    if let Err(e) = &answer {
        tracing::debug!("NetworkManager does not say whether the connection is metered: {e}");
    }
    answer.is_ok_and(means_metered)
}

#[cfg(not(windows))]
fn ask_network_manager() -> zbus::Result<u32> {
    use zbus::zvariant::OwnedValue;
    const NAME: &str = "org.freedesktop.NetworkManager";
    let bus = zbus::blocking::connection::Builder::system()?
        .method_timeout(std::time::Duration::from_secs(3))
        .build()?;
    let answer = bus.call_method(
        Some(NAME),
        "/org/freedesktop/NetworkManager",
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &(NAME, "Metered"),
    )?;
    let value: OwnedValue = answer.body().deserialize()?;
    Ok(u32::try_from(value)?)
}

/// `NMMetered`: 1 is yes and 3 a guess that it is (a phone's hotspot); 0 unknown, 2 no, 4 a guess
/// that it is not.
#[cfg(not(windows))]
fn means_metered(value: u32) -> bool {
    matches!(value, 1 | 3)
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn unknown_is_not_metered() {
        let metered: Vec<u32> = (0..=5).filter(|v| means_metered(*v)).collect();
        assert_eq!(metered, [1, 3]);
    }

    /// With a bus whose NetworkManager says it is metered (python-dbusmock makes one), in
    /// `DBUS_SYSTEM_BUS_ADDRESS`.
    #[test]
    #[ignore = "needs a NetworkManager on a metered connection"]
    fn a_metered_connection() {
        assert_eq!(ask_network_manager().map_err(|e| e.to_string()), Ok(1));
        assert!(is_metered());
    }
}

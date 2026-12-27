//! Session-scoped Windows Filtering Platform guard. All decisions share a
//! private sublayer. Soft permits leave firewall policy in other sublayers intact.
use std::{
    io,
    mem::zeroed,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::HANDLE,
        NetworkManagement::{IpHelper::ConvertInterfaceAliasToLuid, WindowsFilteringPlatform::*},
    },
};
const SUBLAYER: GUID = GUID::from_u128(0x54fdbb65_7340_4e02_b467_157f635341e3);
const LAYERS: [GUID; 2] = [
    FWPM_LAYER_ALE_AUTH_CONNECT_V4,
    FWPM_LAYER_ALE_AUTH_CONNECT_V6,
];
fn check(code: u32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("WFP returned {code:#x}")))
    }
}

pub struct Guard(HANDLE);
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            FwpmEngineClose0(self.0);
        }
    }
}

struct AppId(*mut FWP_BYTE_BLOB);
impl Drop for AppId {
    fn drop(&mut self) {
        unsafe { FwpmFreeMemory0((&mut self.0 as *mut *mut FWP_BYTE_BLOB).cast()) }
    }
}

fn condition(
    key: GUID,
    typ: FWP_DATA_TYPE,
    value: FWP_CONDITION_VALUE0_0,
) -> FWPM_FILTER_CONDITION0 {
    FWPM_FILTER_CONDITION0 {
        fieldKey: key,
        matchType: FWP_MATCH_EQUAL,
        conditionValue: FWP_CONDITION_VALUE0 {
            r#type: typ,
            Anonymous: value,
        },
    }
}

impl Guard {
    fn transaction(&self, apply: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        unsafe {
            check(FwpmTransactionBegin0(self.0, 0))?;
            if let Err(e) = apply() {
                FwpmTransactionAbort0(self.0);
                return Err(e);
            }
            check(FwpmTransactionCommit0(self.0))
        }
    }

    fn filter(
        &self,
        layer: GUID,
        rank: u8,
        action: FWP_ACTION_TYPE,
        conditions: &mut [FWPM_FILTER_CONDITION0],
    ) -> io::Result<()> {
        let mut title: Vec<_> = "DeltaTorX session\0".encode_utf16().collect();
        unsafe {
            let mut f: FWPM_FILTER0 = zeroed();
            f.displayData.name = title.as_mut_ptr();
            f.layerKey = layer;
            f.subLayerKey = SUBLAYER;
            f.weight.r#type = FWP_UINT8;
            f.weight.Anonymous.uint8 = rank;
            f.action.r#type = action;
            f.numFilterConditions = conditions.len() as u32;
            if !conditions.is_empty() {
                f.filterCondition = conditions.as_mut_ptr()
            }
            check(FwpmFilterAdd0(self.0, &f, null_mut(), null_mut()))
        }
    }

    pub fn arm(router: &Path) -> io::Result<Self> {
        Self::create(router, None)
    }
    fn create(router: &Path, test_port: Option<u16>) -> io::Result<Self> {
        let file = router
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let mut name = "DeltaTorX Kill Switch\0".encode_utf16().collect::<Vec<_>>();
        let mut handle = null_mut();
        let mut blob = null_mut();
        unsafe {
            let mut session: FWPM_SESSION0 = zeroed();
            session.flags = FWPM_SESSION_FLAG_DYNAMIC;
            session.txnWaitTimeoutInMSec = 3000;
            session.displayData.name = name.as_mut_ptr();
            check(FwpmEngineOpen0(null(), 10, null(), &session, &mut handle))?;
        }
        let guard = Self(handle);
        unsafe { check(FwpmGetAppIdFromFileName0(file.as_ptr(), &mut blob))? }
        let app = AppId(blob);
        guard.transaction(|| {
            unsafe {
                let mut sl: FWPM_SUBLAYER0 = zeroed();
                sl.subLayerKey = SUBLAYER;
                sl.displayData.name = name.as_mut_ptr();
                sl.weight = 0x9a00;
                check(FwpmSubLayerAdd0(handle, &sl, null_mut()))?;
            }
            for (i, layer) in LAYERS.into_iter().enumerate() {
                guard.filter(
                    layer,
                    12,
                    FWP_ACTION_PERMIT,
                    &mut [condition(
                        FWPM_CONDITION_ALE_APP_ID,
                        FWP_BYTE_BLOB_TYPE,
                        FWP_CONDITION_VALUE0_0 { byteBlob: app.0 },
                    )],
                )?;
                let mut local = condition(
                    FWPM_CONDITION_FLAGS,
                    FWP_UINT32,
                    FWP_CONDITION_VALUE0_0 {
                        uint32: FWP_CONDITION_FLAG_IS_LOOPBACK,
                    },
                );
                local.matchType = FWP_MATCH_FLAGS_ALL_SET;
                if let Some(port) = test_port {
                    // CI covers one ephemeral local port, never the default network.
                    guard.filter(
                        layer,
                        1,
                        FWP_ACTION_BLOCK,
                        &mut [
                            condition(
                                FWPM_CONDITION_IP_REMOTE_PORT,
                                FWP_UINT16,
                                FWP_CONDITION_VALUE0_0 { uint16: port },
                            ),
                            local,
                        ],
                    )?;
                    continue;
                }
                guard.filter(layer, 10, FWP_ACTION_PERMIT, &mut [local])?;
                let (src, dst) = if i == 0 { (68, 67) } else { (546, 547) };
                guard.filter(
                    layer,
                    8,
                    FWP_ACTION_PERMIT,
                    &mut [
                        condition(
                            FWPM_CONDITION_IP_PROTOCOL,
                            FWP_UINT8,
                            FWP_CONDITION_VALUE0_0 { uint8: 17 },
                        ),
                        condition(
                            FWPM_CONDITION_IP_LOCAL_PORT,
                            FWP_UINT16,
                            FWP_CONDITION_VALUE0_0 { uint16: src },
                        ),
                        condition(
                            FWPM_CONDITION_IP_REMOTE_PORT,
                            FWP_UINT16,
                            FWP_CONDITION_VALUE0_0 { uint16: dst },
                        ),
                    ],
                )?;
                guard.filter(layer, 1, FWP_ACTION_BLOCK, &mut [])?;
            }
            Ok(())
        })?;
        Ok(guard)
    }

    pub fn permit_adapter(&self) -> io::Result<()> {
        let alias: Vec<_> = "DeltaTorX\0".encode_utf16().collect();
        let mut luid = unsafe { zeroed() };
        unsafe { check(ConvertInterfaceAliasToLuid(alias.as_ptr(), &mut luid))? }
        let mut id = unsafe { luid.Value };
        self.transaction(|| {
            for layer in LAYERS {
                self.filter(
                    layer,
                    9,
                    FWP_ACTION_PERMIT,
                    &mut [condition(
                        FWPM_CONDITION_IP_LOCAL_INTERFACE,
                        FWP_UINT64,
                        FWP_CONDITION_VALUE0_0 { uint64: &mut id },
                    )],
                )?;
            }
            Ok(())
        })
    }
}

pub fn verify(router: &Path) -> io::Result<()> {
    use std::{
        net::{TcpListener, TcpStream},
        time::Duration,
    };
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let dial = || TcpStream::connect_timeout(&addr, Duration::from_secs(1));
    drop(dial()?);
    let guard = Guard::create(router, Some(addr.port()))?;
    guard.permit_adapter()?;
    if dial().is_ok() {
        return Err(io::Error::other(
            "WFP did not block the isolated test connection.",
        ));
    }
    drop(guard);
    drop(dial()?);
    Ok(())
}

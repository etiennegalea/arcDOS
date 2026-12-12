use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use arcdos_protocol::proto::arcdos::files::v1 as pb;
use arcdos_transfers::{Upload, UploadTarget};
use axum::http::{Extensions, HeaderMap};
use uuid::Uuid;

use super::store::Store;
use crate::workspaces::AccountKey;

const MAX_ACTIVE: usize = 1024;
const MAX_VISIBLE: usize = 100;
const INACTIVE_AFTER: Duration = Duration::from_secs(120);
const CLIENT_HEADER: &str = "x-arcdos-transfer-client";

#[derive(Clone, Copy)]
pub(super) struct Observer {
    account: AccountKey,
    client: Option<Uuid>,
}

impl Observer {
    pub fn from_request(headers: &HeaderMap, extensions: &Extensions) -> Option<Self> {
        Some(Self {
            account: *extensions.get::<AccountKey>()?,
            client: headers
                .get(CLIENT_HEADER)
                .and_then(|value| Uuid::try_parse(value.to_str().ok()?).ok()),
        })
    }
}

#[derive(Clone)]
enum Target {
    Upload(UploadTarget),
    Download(String),
}

#[derive(Clone)]
struct Transfer {
    owner: Observer,
    target: Target,
    name: String,
    total: u64,
    bytes: u64,
    last_update: Instant,
}

#[derive(Default, Clone)]
pub(super) struct LiveTransfers(Arc<Mutex<HashMap<Uuid, Transfer>>>);

impl LiveTransfers {
    fn prune(transfers: &mut HashMap<Uuid, Transfer>) {
        transfers.retain(|_, transfer| transfer.last_update.elapsed() < INACTIVE_AFTER);
    }

    fn insert(&self, id: Uuid, mut transfer: Transfer) {
        if let Ok(mut transfers) = self.0.lock() {
            Self::prune(&mut transfers);
            if let Some(previous) = transfers.get(&id) {
                if previous.owner.account.0 != transfer.owner.account.0 {
                    return;
                }
                transfer.bytes = transfer.bytes.max(previous.bytes);
            } else if transfers.len() >= MAX_ACTIVE {
                return;
            }
            transfers.insert(id, transfer);
        }
    }

    pub fn upload(&self, upload: &Upload, owner: Option<Observer>) {
        if upload.published {
            self.remove(upload.id);
        } else if let Some(owner) = owner {
            self.insert(
                upload.id,
                Transfer {
                    owner,
                    target: Target::Upload(upload.target.clone()),
                    name: upload.target.name.clone(),
                    total: upload.length,
                    bytes: upload.offset,
                    last_update: Instant::now(),
                },
            );
        }
    }

    pub fn download(
        &self,
        owner: Observer,
        entry_id: String,
        name: String,
        total: u64,
    ) -> Download {
        let id = Uuid::new_v4();
        self.insert(
            id,
            Transfer {
                owner,
                target: Target::Download(entry_id),
                name,
                total,
                bytes: 0,
                last_update: Instant::now(),
            },
        );
        Download {
            id,
            transfers: self.clone(),
        }
    }

    pub fn remove(&self, id: Uuid) {
        if let Ok(mut transfers) = self.0.lock() {
            transfers.remove(&id);
        }
    }

    pub fn list(&self, store: &Store, observer: Observer) -> Vec<pb::ActiveTransfer> {
        let Ok(mut transfers) = self.0.lock() else {
            return Vec::new();
        };
        Self::prune(&mut transfers);
        let mut visible: Vec<_> = transfers
            .iter()
            .filter(|(_, transfer)| {
                transfer.owner.account.0 == observer.account.0
                    && !(observer.client.is_some() && transfer.owner.client == observer.client)
            })
            .map(|(id, transfer)| (*id, transfer.clone()))
            .collect();
        drop(transfers);
        visible.sort_unstable_by_key(|(_, transfer)| std::cmp::Reverse(transfer.last_update));
        visible
            .into_iter()
            .filter_map(|(id, transfer)| {
                let direction = match &transfer.target {
                    Target::Upload(target) if store.authorize_upload_target(target).is_ok() => {
                        pb::TransferDirection::TRANSFER_DIRECTION_UPLOAD
                    }
                    Target::Download(id) if store.get(id).is_ok_and(|entry| !entry.trashed()) => {
                        pb::TransferDirection::TRANSFER_DIRECTION_DOWNLOAD
                    }
                    _ => return None,
                };
                Some(pb::ActiveTransfer {
                    transfer_id: id.to_string(),
                    name: transfer.name,
                    direction: direction.into(),
                    size_bytes: transfer.total,
                    transferred_bytes: transfer.bytes,
                    ..Default::default()
                })
            })
            .take(MAX_VISIBLE)
            .collect()
    }
}

pub(super) struct Download {
    id: Uuid,
    transfers: LiveTransfers,
}

impl Download {
    pub fn advance(&self, bytes: usize) {
        if let Ok(mut transfers) = self.transfers.0.lock()
            && let Some(transfer) = transfers.get_mut(&self.id)
        {
            transfer.last_update = Instant::now();
            transfer.bytes = transfer.bytes.saturating_add(bytes as u64);
        }
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        self.transfers.remove(self.id);
    }
}

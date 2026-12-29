//! Packet-per-vector reference for comparing the sender's slab output and buffer reuse.
use super::*;
use crate::fec_gf16::Gf16Fec;

use std::{collections::VecDeque, sync::Mutex};

type PooledBlock = (PacketBlock, usize);

pub(super) const RECYCLED_BLOCK_MAX_PACKETS: usize = 1024;
pub(super) const RECYCLED_POOL_MAX_PACKETS: usize = 4096;

#[derive(Default)]
pub(crate) struct BlockPool(Mutex<VecDeque<PacketBlock>>);

impl BlockPool {
    pub(crate) fn take(&self) -> PacketBlock {
        self.0.lock().unwrap().pop_front().unwrap_or_default()
    }

    pub(crate) fn give(&self, block: PacketBlock) {
        self.recycle(block, VecDeque::push_back);
    }

    pub(super) fn unused(&self, block: PacketBlock) {
        self.recycle(block, VecDeque::push_front);
    }

    fn recycle(&self, mut block: PacketBlock, insert: fn(&mut VecDeque<PacketBlock>, PacketBlock)) {
        if block.capacity() == 0 {
            return;
        }
        if block.len() > RECYCLED_BLOCK_MAX_PACKETS {
            block.truncate(RECYCLED_BLOCK_MAX_PACKETS);
            block.shrink_to(RECYCLED_BLOCK_MAX_PACKETS);
        }
        let mut blocks = self.0.lock().unwrap();
        let pooled: usize = blocks.iter().map(Vec::len).sum();
        if blocks.len() < 16 && pooled + block.len() <= RECYCLED_POOL_MAX_PACKETS {
            insert(&mut blocks, block);
        }
    }

    pub(super) fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

fn pooled<'a>(
    pool: Option<&'a BlockPool>,
    mut next: impl FnMut(&mut PacketBlock) -> Result<usize> + 'a,
) -> impl Iterator<Item = Result<PooledBlock>> + 'a {
    std::iter::from_fn(move || {
        let mut packets = pool.map(BlockPool::take).unwrap_or_default();
        match next(&mut packets) {
            Ok(0) => {
                if let Some(pool) = pool {
                    pool.unused(packets);
                }
                None
            }
            Ok(filled) => Some(Ok((packets, filled))),
            Err(error) => {
                if let Some(pool) = pool {
                    pool.give(packets);
                }
                Some(Err(error))
            }
        }
    })
}

impl VideoPacketizer {
    /// Prepare each FEC block only when the sender needs it. Earlier blocks
    /// can leave while later blocks still need framing, parity and encryption.
    /// Dropping the iterator discards the unsent remainder of this frame.
    pub(crate) fn pyrowave_blocks<'a>(
        &'a mut self,
        payload: impl Into<Payload<'a>>,
        timestamp: u32,
        latency_us: u64,
        fec: PyrowaveFec,
    ) -> Result<(usize, bool, impl Iterator<Item = Result<PacketBlock>> + 'a)> {
        self.pyrowave_blocks_in(payload, timestamp, latency_us, fec, None)
    }
    /// [`Self::pyrowave_blocks`], building each block in a buffer from `pool`
    /// when there is one, so a sent block's packets are filled again.
    pub(crate) fn pyrowave_blocks_in<'a>(
        &'a mut self,
        payload: impl Into<Payload<'a>>,
        timestamp: u32,
        latency_us: u64,
        fec: PyrowaveFec,
        pool: Option<&'a BlockPool>,
    ) -> Result<(usize, bool, impl Iterator<Item = Result<PacketBlock>> + 'a)> {
        let (count, limited, blocks) =
            self.pyrowave_blocks_pooled(payload, timestamp, latency_us, fec, pool)?;
        Ok((
            count,
            limited,
            blocks.map(|item| {
                item.map(|(mut packets, filled)| {
                    packets.truncate(filled);
                    packets
                })
            }),
        ))
    }
    /// [`Self::pyrowave_blocks_in`] returning `(PacketBlock, valid_count)`
    /// without truncating `packets`, so pooled shard buffers are preserved
    /// across alternating critical and detail block sizes.
    pub(crate) fn pyrowave_blocks_pooled<'a>(
        &'a mut self,
        payload: impl Into<Payload<'a>>,
        timestamp: u32,
        latency_us: u64,
        fec: PyrowaveFec,
        pool: Option<&'a BlockPool>,
    ) -> Result<(usize, bool, impl Iterator<Item = Result<PooledBlock>> + 'a)> {
        self.pyrowave_blocks_pooled_with_options(
            payload,
            timestamp,
            latency_us,
            fec,
            pool,
            FrameOptions::default(),
        )
    }
    /// [`Self::pyrowave_blocks_pooled`] with [`FrameOptions`] (ChaCha20 key, LTR flags, and
    /// optional capture-start timestamp).
    pub(crate) fn pyrowave_blocks_pooled_with_options<'a>(
        &'a mut self,
        payload: impl Into<Payload<'a>>,
        timestamp: u32,
        latency_us: u64,
        fec: PyrowaveFec,
        pool: Option<&'a BlockPool>,
        options: FrameOptions,
    ) -> Result<(usize, bool, impl Iterator<Item = Result<PooledBlock>> + 'a)> {
        let (count, limited, next) = self.frame_blocks_with_options(
            payload.into(),
            true,
            false,
            timestamp,
            latency_us,
            Some(fec),
            None,
            options,
            Self::fill_block,
        )?;
        Ok((count, limited, pooled(pool, next)))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn gf16_blocks_pooled_with_options<'a>(
        &'a mut self,
        payload: impl Into<Payload<'a>>,
        idr: bool,
        after_invalidation: bool,
        timestamp: u32,
        latency_us: u64,
        fec: Gf16Fec,
        pool: Option<&'a BlockPool>,
        options: FrameOptions,
    ) -> Result<(usize, impl Iterator<Item = Result<PooledBlock>> + 'a)> {
        let (packet_count, _, next) = self.gf16_blocks_with_options(
            payload,
            idr,
            after_invalidation,
            timestamp,
            latency_us,
            fec,
            options,
        )?;
        Ok((packet_count, pooled(pool, next)))
    }
}

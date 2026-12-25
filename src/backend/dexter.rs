//! Local Dexter-1 0.8B GPU readiness detection, HuggingFace downloader,
//! and Protocol 106 MessagePack WebSocket client.

use crate::events::{DexterStatusSnapshot, GpuReadinessInfo, UiEvent, UiSender};
use crate::voice::downloader;
use http::header::{HeaderName, HeaderValue};
use image::ImageEncoder;
use std::io::Cursor;
use std::net::{TcpStream, ToSocketAddrs};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const DEXTER_HF_BASE: &str =
    "https://huggingface.co/SteelmanLabs/Dexter-1-0.8B/resolve/main/";

pub const DEXTER_MODEL_FILES: &[&str] = &[
    "config.json",
    "model_settings.json",
    "pretrained_model/config.json",
    "pretrained_model/model.safetensors",
    "pretrained_model/policy_preprocessor_step_5_normalizer_processor.safetensors",
    "processor/config.json",
    "processor/preprocessor_config.json",
    "processor/tokenizer.json",
    "processor/tokenizer_config.json",
    "processor/vocab.json",
    "processor/merges.txt",
    "processor/chat_template.jinja",
];

pub const PROTOCOL_VERSION: u64 = 106;

const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const WS_IO_TIMEOUT: Duration = Duration::from_secs(20);
const WS_WARMUP_TIMEOUT: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------
// Native DXGI GPU Readiness Detection
// ---------------------------------------------------------------------------

pub fn classify_gpu_readiness(
    gpu_name: &str,
    vendor_id: u32,
    vram_mb: u64,
    has_cuda_driver: bool,
) -> GpuReadinessInfo {
    let vendor = match vendor_id {
        0x10DE => "NVIDIA",
        0x1002 => "AMD",
        0x8086 => "Intel",
        _ => "Other",
    }
    .to_string();

    let recommended = vendor_id == 0x10DE && has_cuda_driver && vram_mb >= 4000;
    let suitable_for_dexter = vendor_id == 0x10DE && has_cuda_driver && vram_mb >= 2500;

    let clean_name = if gpu_name.trim().is_empty() {
        "GPU tidak dikenal".to_string()
    } else {
        gpu_name.trim().to_string()
    };

    let reason = if recommended {
        format!(
            "{} ({} MB VRAM) dengan driver CUDA siap menjalankan Dexter-1 0.8B secara lokal.",
            clean_name, vram_mb
        )
    } else if suitable_for_dexter {
        format!(
            "{} ({} MB VRAM, CUDA aktif) bisa menjalankan Dexter-1 0.8B secara lokal, namun VRAM di bawah rekomendasi 4 GB (performa mungkin terbatas).",
            clean_name, vram_mb
        )
    } else if vendor_id == 0x10DE && !has_cuda_driver {
        format!(
            "{} terdeteksi tetapi driver CUDA tidak ditemukan. SelaBar akan memakai UIA + Vision Cloud fallback sampai driver NVIDIA/CUDA terpasang.",
            clean_name
        )
    } else if vendor_id == 0x10DE {
        format!(
            "{} hanya memiliki {} MB VRAM (minimal 2500 MB untuk Dexter-1 0.8B lokal). SelaBar akan memakai UIA + Vision Cloud fallback.",
            clean_name, vram_mb
        )
    } else {
        format!(
            "{} ({}, {} MB VRAM) tidak mendukung akselerasi CUDA lokal untuk Dexter-1 0.8B. SelaBar akan otomatis memakai UIA + Vision Cloud fallback.",
            clean_name, vendor, vram_mb
        )
    };

    GpuReadinessInfo {
        gpu_name: clean_name,
        vendor,
        vram_mb,
        has_cuda_driver,
        suitable_for_dexter,
        recommended,
        reason,
    }
}

pub fn detect_gpu_readiness() -> GpuReadinessInfo {
    let has_cuda = downloader::has_nvidia_gpu();
    let mut best: Option<(String, u32, u64)> = None;

    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut idx = 0u32;
            while let Ok(adapter) = factory.EnumAdapters1(idx) {
                idx += 1;
                let Ok(desc) = adapter.GetDesc1() else {
                    continue;
                };
                if (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0 {
                    continue;
                }
                let nul_pos = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..nul_pos])
                    .trim()
                    .to_string();
                let vram_mb = (desc.DedicatedVideoMemory as u64) / (1024 * 1024);
                let vendor_id = desc.VendorId;

                let replace = match &best {
                    None => true,
                    Some((_, best_vendor, best_vram)) => {
                        vram_mb > *best_vram
                            || (vram_mb == *best_vram
                                && vendor_id == 0x10DE
                                && *best_vendor != 0x10DE)
                    }
                };
                if replace {
                    best = Some((name, vendor_id, vram_mb));
                }
            }
        }
    }

    match best {
        Some((name, vendor_id, vram_mb)) => {
            classify_gpu_readiness(&name, vendor_id, vram_mb, has_cuda)
        }
        None => classify_gpu_readiness("Tidak terdeteksi", 0, 0, has_cuda),
    }
}

// ---------------------------------------------------------------------------
// Model Directory & Real HuggingFace Downloader
// ---------------------------------------------------------------------------

pub const DEXTER_SERVER_ZIP_URL: &str =
    "https://github.com/Steelman-Labs/dexter/archive/refs/tags/v0.1.3.zip";
pub const UV_WIN_ZIP_URL: &str =
    "https://github.com/astral-sh/uv/releases/latest/download/uv-x86_64-pc-windows-msvc.zip";

const LOCAL_RUNNER_SCRIPT: &str = r##"import asyncio
import gc
import hashlib
import json
import logging
import os
import shutil
import sys
import time
from collections import OrderedDict
from collections.abc import Iterator
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from http import HTTPStatus
from pathlib import Path
from urllib.parse import urlsplit

import msgpack
import numpy as np
import torch
import torch.nn.functional as F
from websockets.asyncio.server import ServerConnection
from websockets.asyncio.server import serve as listen
from websockets.exceptions import ConnectionClosed
from websockets.http11 import Request

from dexter_model.episode import (
    FOVEA_BOX_KEY,
    FOVEA_KEY,
    IMAGE_KEY,
    SOURCE_SCREEN_WH,
    PixelSize,
    decode_jpeg_chw,
)
from dexter_model.inference import (
    HostCopy,
    PyTorchBackend,
    decode_steps,
    load_checkpoint_stats,
    load_preprocessor,
    move_to_device,
    read_outputs,
    require_step_pointer,
    select_outputs,
    setup_backend,
    validate_pointer_normalization,
)
from dexter_model.policy import GuiVLAPolicy
from dexter_model.prefix import (
    Segment,
    assemble_prefix_batch,
    compute_native_image_size,
    count_head_slots,
    count_layout_tokens,
    encode_same_size_images,
    gather_slots,
    merged_patch_pixels,
    rendered_grid,
    require_layout_fits,
)
from dexter_server.config import (
    CAPTURE_SIZES,
    CLOSE_TIMEOUT_S,
    LOG_FORMAT,
    MAX_MESSAGE_BYTES,
    NOT_FOUND,
    PING_S,
    PRETRAINED_DIR,
    PRETRAINED_FILES,
    PROCESSOR_DIR,
    SESSION_OVER,
    WEBSOCKET_ROUTE,
    WRONG_KEY,
)
from dexter_server.model_settings import ModelSettings, load_model_settings
from dexter_server.runner import (
    Fire,
    FireResult,
    Runner,
    bind_thread,
    require_dexter_config,
)
from dexter_server.server import (
    is_websocket_route,
    key_matches,
    read_bearer,
    read_key,
    stop_on_signals,
)
from dexter_server.session import (
    CallClock,
    Connection,
    ModelCall,
    build_thin_config,
    decide_step_status,
)
from vla_protocol import messages as thin

log = logging.getLogger("selabar.dexter")

_DELTA_MASKS: dict[tuple[str, int], tuple[torch.Tensor, torch.Tensor, torch.Tensor]] = {}


def _get_delta_masks(device: torch.device, chunk_size: int):
    key = (str(device), chunk_size)
    cached = _DELTA_MASKS.get(key)
    if cached is not None:
        return cached
    mask_upper = torch.triu(
        torch.ones(chunk_size, chunk_size, dtype=torch.bool, device=device), diagonal=0
    )
    mask_strict = torch.triu(
        torch.ones(chunk_size, chunk_size, dtype=torch.bool, device=device), diagonal=1
    )
    eye = torch.eye(chunk_size, dtype=torch.float32, device=device)
    _DELTA_MASKS[key] = (mask_upper, mask_strict, eye)
    return mask_upper, mask_strict, eye


def _fast_chunk_gated_delta_rule(
    query: torch.Tensor,
    key: torch.Tensor,
    value: torch.Tensor,
    g: torch.Tensor,
    beta: torch.Tensor,
    chunk_size: int = 64,
    initial_state: torch.Tensor | None = None,
    output_final_state: bool = False,
    use_qk_l2norm_in_kernel: bool = False,
):
    """Vectorized drop-in replacement for transformers' 63-iteration Python loop in
    `torch_chunk_gated_delta_rule`, using cuBLAS `solve_triangular` + parallel chunk GEMM.
    Bit-equivalent (~1e-4 bf16) and >2x faster on consumer Windows GPUs without `fla`."""
    initial_dtype = query.dtype
    if use_qk_l2norm_in_kernel:
        query = F.normalize(query.float(), p=2, dim=-1, eps=1e-6)
        key = F.normalize(key.float(), p=2, dim=-1, eps=1e-6)
    query, key, value, beta, g = [
        x.transpose(1, 2).contiguous().to(torch.float32)
        for x in (query, key, value, beta, g)
    ]
    batch_size, num_heads, sequence_length, k_head_dim = key.shape
    v_head_dim = value.shape[-1]
    pad_size = (chunk_size - sequence_length % chunk_size) % chunk_size
    if pad_size:
        query = F.pad(query, (0, 0, 0, pad_size))
        key = F.pad(key, (0, 0, 0, pad_size))
        value = F.pad(value, (0, 0, 0, pad_size))
        beta = F.pad(beta, (0, pad_size))
        g = F.pad(g, (0, pad_size))
    total_sequence_length = sequence_length + pad_size
    num_chunks = total_sequence_length // chunk_size
    query = query * (k_head_dim ** -0.5)

    v_beta = value * beta.unsqueeze(-1)
    k_beta = key * beta.unsqueeze(-1)
    query, key, value, k_beta, v_beta = [
        x.reshape(batch_size, num_heads, num_chunks, chunk_size, x.shape[-1])
        for x in (query, key, value, k_beta, v_beta)
    ]
    g = g.reshape(batch_size, num_heads, num_chunks, chunk_size).cumsum(dim=-1)

    mask_upper, mask_strict, eye = _get_delta_masks(query.device, chunk_size)
    decay_mask = ((g.unsqueeze(-1) - g.unsqueeze(-2)).tril().exp()).tril()
    a_mat = ((k_beta @ key.transpose(-1, -2)) * decay_mask).masked_fill(mask_upper, 0.0)
    g_exp = g.exp()
    rhs = torch.cat([v_beta, k_beta * g_exp.unsqueeze(-1)], dim=-1)
    solved = torch.linalg.solve_triangular(eye + a_mat, rhs, upper=False, unitriangular=True)
    value = solved[..., :v_head_dim]
    k_cumdecay = solved[..., v_head_dim:]

    q_attn_all = ((query @ key.transpose(-1, -2)) * decay_mask).masked_fill(mask_strict, 0.0)
    q_g_all = query * g_exp.unsqueeze(-1)
    g_last = g[..., -1:]
    decay_last_all = g_last.exp().unsqueeze(-1)
    k_decay_all = (key * (g_last - g).exp().unsqueeze(-1)).transpose(-1, -2)

    last_recurrent_state = (
        torch.zeros(
            batch_size, num_heads, k_head_dim, v_head_dim, dtype=value.dtype, device=value.device
        )
        if initial_state is None
        else initial_state.to(value)
    )
    core_attn_out = torch.empty_like(value)
    for i in range(num_chunks):
        v_new = value[:, :, i] - k_cumdecay[:, :, i] @ last_recurrent_state
        core_attn_out[:, :, i] = (
            q_g_all[:, :, i] @ last_recurrent_state + q_attn_all[:, :, i] @ v_new
        )
        last_recurrent_state = (
            last_recurrent_state * decay_last_all[:, :, i] + k_decay_all[:, :, i] @ v_new
        )

    if not output_final_state:
        last_recurrent_state = None
    core_attn_out = core_attn_out.reshape(
        batch_size, num_heads, total_sequence_length, v_head_dim
    )[:, :, :sequence_length]
    return core_attn_out.transpose(1, 2).contiguous().to(initial_dtype), last_recurrent_state


def _patch_qwen_gated_delta_net(policy: GuiVLAPolicy) -> int:
    """Replaces slow pure-Python `torch_chunk_gated_delta_rule` fallback on Windows."""
    patched = 0
    try:
        from transformers.models.qwen3_5.modeling_qwen3_5 import (
            torch_chunk_gated_delta_rule,
        )
    except Exception:
        return 0
    for mod in policy.modules():
        fn = getattr(mod, "chunk_gated_delta_rule", None)
        if fn is torch_chunk_gated_delta_rule:
            mod.chunk_gated_delta_rule = _fast_chunk_gated_delta_rule
            patched += 1
    return patched


def _place_same_volume(target: Path, link: Path) -> None:
    """Zero-copy same-volume hardlink (or symlink), avoiding 4.4 GB copies to C:."""
    for make in (link.hardlink_to, link.symlink_to):
        try:
            make(target)
            return
        except OSError:
            continue
    shutil.copyfile(target, link)


@contextmanager
def loadable_checkpoint_same_volume(model_dir: Path) -> Iterator[Path]:
    source = model_dir / PRETRAINED_DIR
    config = json.loads((source / "config.json").read_text(encoding="utf-8"))
    config["vlm_model_name"] = str((model_dir / PROCESSOR_DIR).resolve())
    config["load_vlm_weights"] = False

    scratch_root = model_dir.parent / ".ckpt_scratch"
    scratch_root.mkdir(parents=True, exist_ok=True)
    for child in list(scratch_root.iterdir()):
        if child.is_dir() and child.name.startswith("run_"):
            shutil.rmtree(child, ignore_errors=True)

    run_dir = scratch_root / f"run_{os.getpid()}_{int(time.time() * 1000)}"
    pretrained = run_dir / PRETRAINED_DIR
    pretrained.mkdir(parents=True, exist_ok=True)
    try:
        for file in PRETRAINED_FILES:
            if file != "config.json":
                _place_same_volume((source / file).resolve(), pretrained / file)
        (pretrained / "config.json").write_text(json.dumps(config), encoding="utf-8")
        yield run_dir
    finally:
        shutil.rmtree(run_dir, ignore_errors=True)


def _upload_pinned(value, device: torch.device):
    if isinstance(value, torch.Tensor):
        if device.type == "cuda" and value.device.type == "cpu":
            try:
                return value.pin_memory().to(device, non_blocking=True)
            except RuntimeError:
                return value.to(device)
        return value.to(device)
    if isinstance(value, list) and value and isinstance(value[0], torch.Tensor):
        return [_upload_pinned(t, device) for t in value]
    return value


class VisionCache:
    """DeskDive-inspired paired Global + Fovea ViT + decoded-frame LRU cache,
    adaptively bounded for 4 GB+ consumer GPUs."""

    def __init__(self, max_decoded: int, max_global: int, max_fovea: int) -> None:
        self.max_decoded = max(1, max_decoded)
        self.max_global = max(1, max_global)
        self.max_fovea = max(1, max_fovea)
        self._decoded: OrderedDict[bytes, torch.Tensor] = OrderedDict()
        self._global: OrderedDict[tuple[bytes, tuple[int, int]], torch.Tensor] = OrderedDict()
        self._fovea: OrderedDict[tuple[bytes, tuple[float, ...]], torch.Tensor] = OrderedDict()
        self.hits = 0
        self.misses = 0

    def decode_jpeg(self, jpeg: bytes) -> tuple[bytes, torch.Tensor]:
        digest = hashlib.blake2b(jpeg, digest_size=16).digest()
        hit = self._decoded.get(digest)
        if hit is not None:
            self._decoded.move_to_end(digest)
            return digest, hit
        tensor = decode_jpeg_chw(jpeg)
        self._decoded[digest] = tensor
        while len(self._decoded) > self.max_decoded:
            self._decoded.popitem(last=False)
        return digest, tensor

    def get_global(self, digest: bytes, target_hw: tuple[int, int]) -> torch.Tensor | None:
        key = (digest, target_hw)
        hit = self._global.get(key)
        if hit is not None:
            self._global.move_to_end(key)
            self.hits += 1
            return hit
        self.misses += 1
        return None

    def put_global(self, digest: bytes, target_hw: tuple[int, int], emb: torch.Tensor) -> None:
        key = (digest, target_hw)
        self._global[key] = emb.detach()
        self._global.move_to_end(key)
        while len(self._global) > self.max_global:
            _, old = self._global.popitem(last=False)
            del old

    def get_fovea(self, digest: bytes, box_key: tuple[float, ...]) -> torch.Tensor | None:
        key = (digest, box_key)
        hit = self._fovea.get(key)
        if hit is not None:
            self._fovea.move_to_end(key)
            self.hits += 1
            return hit
        self.misses += 1
        return None

    def put_fovea(self, digest: bytes, box_key: tuple[float, ...], emb: torch.Tensor) -> None:
        key = (digest, box_key)
        self._fovea[key] = emb.detach()
        self._fovea.move_to_end(key)
        while len(self._fovea) > self.max_fovea:
            _, old = self._fovea.popitem(last=False)
            del old


class OptimizedDexterRunner(Runner):
    """DeskDive-tuned Dexter-1 0.8B runner for 4 GB+ consumer GPUs."""

    def __init__(
        self,
        backend: PyTorchBackend,
        config,
        capture_sizes: tuple[PixelSize, ...],
        device: str,
        weight_dtype: torch.dtype,
        vram_total_mb: float,
        compile_vision: bool,
    ) -> None:
        self.device = torch.device(device)
        self.weight_dtype = weight_dtype
        self.vram_total_mb = vram_total_mb
        self.compile_vision = compile_vision
        self._compiled_visual = None
        self._compile_failed = False

        if self.device.type == "cuda" and vram_total_mb <= 5600.0:
            self.cache = VisionCache(max_decoded=4, max_global=2, max_fovea=2)
        elif self.device.type == "cuda" and vram_total_mb <= 10500.0:
            self.cache = VisionCache(max_decoded=6, max_global=4, max_fovea=4)
        else:
            self.cache = VisionCache(max_decoded=8, max_global=8, max_fovea=6)

        executor = ThreadPoolExecutor(
            max_workers=1, initializer=bind_thread, initargs=(self.device,)
        )
        super().__init__(config, backend.image_pipeline, capture_sizes, executor)
        self.backend = backend

    @classmethod
    def load(
        cls,
        model_dir: Path,
        device_str: str,
        capture_sizes: tuple[PixelSize, ...],
    ) -> "OptimizedDexterRunner":
        req_device = torch.device(device_str)
        if req_device.type == "cuda" and not torch.cuda.is_available():
            log.warning("CUDA tidak tersedia, fallback ke CPU.")
            req_device = torch.device("cpu")

        bind_thread(req_device)
        vram_total_mb = 0.0
        weight_dtype = torch.float32
        compile_vision = os.environ.get("SELABAR_DEXTER_COMPILE_VISION", "0").strip() in (
            "1",
            "true",
            "yes",
        )

        if req_device.type == "cuda":
            props = torch.cuda.get_device_properties(req_device)
            vram_total_mb = props.total_memory / (1024.0 * 1024.0)
            torch.backends.cuda.matmul.allow_tf32 = True
            torch.backends.cudnn.allow_tf32 = True
            torch.backends.cudnn.benchmark = True
            torch.set_float32_matmul_precision("high")
            if torch.cuda.is_bf16_supported():
                weight_dtype = torch.bfloat16
            else:
                weight_dtype = torch.float16
            log.info(
                "CUDA GPU: %s (%.0f MB VRAM) -> memuat Dexter-1 0.8B dalam %s (pointer_head=fp32)",
                props.name,
                vram_total_mb,
                str(weight_dtype).replace("torch.", ""),
            )

        t0 = time.perf_counter()
        with loadable_checkpoint_same_volume(model_dir) as checkpoint_dir:
            pretrained_dir = checkpoint_dir / PRETRAINED_DIR
            policy = GuiVLAPolicy.from_pretrained(pretrained_dir)
            policy.eval()
            if req_device.type == "cuda":
                policy.to(dtype=weight_dtype)
            policy.to(req_device)
            policy.config.device = str(req_device)
            policy.config.pad_language_to = "max_length"
            stats = load_checkpoint_stats(pretrained_dir)
            preprocessor = load_preprocessor(policy.config, stats)

        require_dexter_config(policy.config)
        patched_layers = _patch_qwen_gated_delta_net(policy)
        backend = setup_backend(
            policy, preprocessor, stats["action"], pointer_fp32=True
        )
        gc.collect()
        if req_device.type == "cuda":
            torch.cuda.empty_cache()
            alloc_mb = torch.cuda.memory_allocated(req_device) / (1024.0 * 1024.0)
            res_mb = torch.cuda.memory_reserved(req_device) / (1024.0 * 1024.0)
            log.info(
                "Dexter-1 siap dalam %.2fs | VRAM allocated=%.0f MB reserved=%.0f MB / %.0f MB | fast_delta_layers=%d",
                time.perf_counter() - t0,
                alloc_mb,
                res_mb,
                vram_total_mb,
                patched_layers,
            )

        return cls(
            backend,
            policy.config,
            capture_sizes,
            str(req_device),
            weight_dtype,
            vram_total_mb,
            compile_vision,
        )

    def _encode_single_image_cached(self, backbone, image_tensor: torch.Tensor) -> torch.Tensor:
        flat, _, grid = backbone.prepare_one_image(image_tensor)
        visual = backbone.vision_tower()
        if self.compile_vision and self.device.type == "cuda" and not self._compile_failed:
            if self._compiled_visual is None:
                try:
                    self._compiled_visual = torch.compile(
                        encode_same_size_images,
                        backend="cudagraphs",
                        fullgraph=True,
                        dynamic=False,
                    )
                    log.info("Vision tower CUDA-graph compile aktif.")
                except Exception as exc:
                    self._compile_failed = True
                    log.warning("CUDA-graph compile dilewati (%s), memakai eager.", exc)
            if self._compiled_visual is not None:
                try:
                    return self._compiled_visual(visual, flat, grid, 1).unsqueeze(0)
                except Exception as exc:
                    self._compile_failed = True
                    self._compiled_visual = None
                    log.warning("CUDA-graph vision fallback ke eager (%s).", exc)
        return encode_same_size_images(visual, flat, grid, 1).unsqueeze(0)

    def _run_cached_inference(self, prepared, digest: bytes):
        policy = self.backend.policy
        model = policy.model
        config = policy.config
        action_stats = self.backend.action_stats
        backbone = model.vlm_with_expert
        device = self.device
        on_cuda = device.type == "cuda"
        amp_dtype = self.weight_dtype if on_cuda else torch.float32

        validate_pointer_normalization(config, action_stats)
        raw_batch = prepared.batch
        layout = prepared.layout

        raw_frames = raw_batch[IMAGE_KEY]
        src_h, src_w = int(raw_frames.shape[-2]), int(raw_frames.shape[-1])
        target_hw = compute_native_image_size(
            src_h, src_w, backbone.pixel_stats, backbone.max_image_pixels
        )
        global_emb = self.cache.get_global(digest, target_hw)

        fovea_emb = None
        fovea_box_key: tuple[float, ...] | None = None
        has_fovea = config.fovea_crop_px is not None and FOVEA_KEY in raw_batch
        if has_fovea and FOVEA_BOX_KEY in raw_batch:
            fbox = raw_batch[FOVEA_BOX_KEY]
            fovea_box_key = tuple(round(float(v), 4) for v in fbox.flatten().tolist())
            fovea_emb = self.cache.get_fovea(digest, fovea_box_key)

        batch = {}
        for key, val in raw_batch.items():
            if key == IMAGE_KEY and global_emb is not None:
                continue
            if key == FOVEA_KEY and fovea_emb is not None:
                continue
            batch[key] = _upload_pinned(val, device)

        source_wh = batch.get(SOURCE_SCREEN_WH)
        factor = merged_patch_pixels(backbone.vlm.config.vision_config)
        frame_grids = [rendered_grid(target_hw, factor)]
        fovea_grids = (
            [rendered_grid((config.fovea_render_px, config.fovea_render_px), factor)]
            if has_fovea
            else None
        )
        require_layout_fits(
            layout,
            frame_grids,
            n_states=batch["observation.state"].shape[1],
            fovea_grids=fovea_grids,
            head_tokens=(
                0 if model.head_tokens is None else model.head_tokens.num_embeddings
            ),
        )
        token_counts = count_layout_tokens(layout)
        head_tokens = count_head_slots(layout)
        dev_layout = layout.to(device)

        with (
            torch.inference_mode(),
            torch.autocast(device.type, amp_dtype, enabled=on_cuda),
        ):
            state = policy.prepare_state(batch)
            projection_state = config.action_coordinates.encode(state, source_wh)

            if global_emb is None:
                images = policy.prepare_images(batch)
                global_emb = self._encode_single_image_cached(backbone, images[0])
                self.cache.put_global(digest, target_hw, global_emb)

            if has_fovea and fovea_emb is None:
                fovea_imgs = policy.prepare_fovea_native(batch)
                fovea_emb = self._encode_single_image_cached(backbone, fovea_imgs[0])
                if fovea_box_key is not None:
                    self.cache.put_fovea(digest, fovea_box_key, fovea_emb)

            text = backbone.embed_language_tokens(dev_layout.token_ids)
            state_emb = model.state_proj(
                projection_state.to(dtype=model.state_proj.weight.dtype)
            )
            sources: dict[int, torch.Tensor] = {
                Segment.TEXT: text,
                Segment.STATE: state_emb.to(text.dtype),
                Segment.FRAME: global_emb.to(text.dtype),
            }
            if has_fovea and fovea_emb is not None:
                sources[Segment.FOVEA] = fovea_emb.to(text.dtype)
            if model.head_tokens is not None:
                sources[Segment.HEAD] = model.head_tokens.weight.to(text.dtype).expand(
                    1, -1, -1
                )

            prefix = assemble_prefix_batch(
                dev_layout, gather_slots(dev_layout, sources), token_counts, head_tokens
            )
            prefix_hidden = model.encode_prefix(prefix)
            auxiliary = model.predict_heads(prefix_hidden, prefix)
            require_step_pointer(auxiliary)
            x_t = decode_steps(model, auxiliary, state, source_wh)
            copy = HostCopy.start(
                select_outputs(config, x_t, batch, action_stats, auxiliary)
            )

        actions, raw, pointer, status = read_outputs(copy.wait())
        return list(actions), list(raw), pointer, status

    def run(self, fire: Fire) -> FireResult:
        digests: list[bytes] = []
        frames: list[torch.Tensor] = []
        for jpeg in fire.jpegs:
            d, frame = self.cache.decode_jpeg(jpeg)
            self.sizes.require(PixelSize(width=frame.shape[2], height=frame.shape[1]))
            digests.append(d)
            frames.append(frame)
        pair_digest = hashlib.blake2b(b"".join(digests), digest_size=16).digest()
        states = [torch.tensor(s, dtype=torch.float32) for s in fire.states]
        prepared = self.backend.prepare_batch(
            [frames], [states], [fire.task], obs_times_B=[fire.times]
        )
        actions, raw, pointer, status = self._run_cached_inference(prepared, pair_digest)

        if not np.isfinite(raw).all():
            raise ValueError("the model returned a non-finite chunk")
        return FireResult(
            actions[0], tuple(pointer[0].tolist()), tuple(status[0].tolist())
        )

    def health_payload(self, model_name: str) -> dict:
        vram_alloc_mb = 0.0
        if self.device.type == "cuda":
            vram_alloc_mb = round(
                torch.cuda.memory_allocated(self.device) / (1024.0 * 1024.0), 1
            )
        return {
            "ok": True,
            "model": model_name,
            "device": str(self.device),
            "dtype": str(self.weight_dtype).replace("torch.", ""),
            "vram_alloc_mb": vram_alloc_mb,
            "vram_total_mb": round(self.vram_total_mb, 1),
            "cache_hits": self.cache.hits,
            "cache_misses": self.cache.misses,
        }


class SelaBarConnection(Connection):
    """Protocol 106 connection that shares a server-wide inference lock and
    includes exact `pointer_xy` alongside `rows` in actions responses."""

    def __init__(
        self,
        ws: ServerConnection,
        runner: Runner,
        config: thin.ServerConfigMessage,
        thresholds,
        checked_sizes: set[tuple[int, int]],
        clock: CallClock,
        shared_model_lock: asyncio.Lock,
    ) -> None:
        super().__init__(ws, runner, config, thresholds, checked_sizes, clock)
        self.model_lock = shared_model_lock

    async def send_actions(
        self, call: ModelCall, result: FireResult, elapsed_ms: float
    ) -> None:
        first_frame_id = call.frame_id + self.runner.checkpoint.action_offset
        status = decide_step_status(result.task_status, self.thresholds)
        payload = {
            "type": thin.MessageType.ACTIONS.value,
            "session_id": call.session_id,
            "rows": [list(map(float, row)) for row in result.actions.tolist()],
            "pointer_xy": [float(result.pointer_xy[0]), float(result.pointer_xy[1])],
            "first_frame_id": int(first_frame_id),
            "obs_frame_id": int(call.frame_id),
            "inference_ms": float(elapsed_ms),
            "step_status": status.value,
        }
        await self.ws.send(msgpack.packb(payload, use_bin_type=True))


class SelaBarSessionServer:
    """Multi-client safe Protocol 106 WebSocket server with HTTP GET /healthz."""

    def __init__(
        self,
        runner: OptimizedDexterRunner,
        settings: ModelSettings,
        key: str | None,
    ) -> None:
        if key == "":
            raise ValueError("the key must be None or a non-empty string")
        self.runner = runner
        self.settings = settings
        self.key = key
        self.thin_config = build_thin_config(runner.checkpoint, settings)
        self.thresholds = settings.step_status
        self.checked_sizes: set[tuple[int, int]] = set()
        self.clock = CallClock()
        self.shared_model_lock = asyncio.Lock()
        self.clients: set[ServerConnection] = set()
        self.stopped: asyncio.Future[None] = asyncio.get_running_loop().create_future()

    def stop(self) -> None:
        if not self.stopped.done():
            self.stopped.set_result(None)

    def _process_request(self, connection: ServerConnection, request: Request):
        path = urlsplit(request.path).path
        if path in ("/healthz", "/health"):
            body = json.dumps(self.runner.health_payload(self.settings.name))
            return connection.respond(HTTPStatus.OK, body)
        return None

    async def run(self, host: str, port: int) -> None:
        async with listen(
            self.take_client,
            host,
            port,
            compression=None,
            max_size=MAX_MESSAGE_BYTES,
            ping_interval=PING_S,
            ping_timeout=PING_S,
            close_timeout=CLOSE_TIMEOUT_S,
            process_request=self._process_request,
        ):
            log.info(
                "SelaBar Dexter server ready on ws://%s:%d%s (healthz: http://%s:%d/healthz)",
                host,
                port,
                WEBSOCKET_ROUTE,
                host,
                port,
            )
            await self.stopped
            await asyncio.gather(
                *(
                    ws.close(SESSION_OVER, "the server is stopping")
                    for ws in list(self.clients)
                ),
                return_exceptions=True,
            )

    def _refusal_for(self, ws: ServerConnection) -> tuple[int, str] | None:
        assert ws.request is not None
        if self.key is not None and not (
            is_websocket_route(ws.request)
            and key_matches(read_bearer(ws.request), self.key)
        ):
            return WRONG_KEY, "wrong or missing key"
        if not is_websocket_route(ws.request):
            return NOT_FOUND, f"the server speaks on {WEBSOCKET_ROUTE} only"
        if self.stopped.done():
            return SESSION_OVER, "the server is stopping"
        return None

    async def take_client(self, ws: ServerConnection) -> None:
        refusal = self._refusal_for(ws)
        if refusal is not None:
            await ws.close(*refusal)
            return
        self.clients.add(ws)
        try:
            try:
                first = await ws.recv(decode=False)
            except ConnectionClosed:
                return
            conn = SelaBarConnection(
                ws,
                self.runner,
                self.thin_config,
                self.thresholds,
                self.checked_sizes,
                self.clock,
                self.shared_model_lock,
            )
            await conn.serve(first)
        finally:
            self.clients.discard(ws)


async def _serve_async(
    runner: OptimizedDexterRunner,
    settings: ModelSettings,
    key: str | None,
    host: str,
    port: int,
) -> None:
    server = SelaBarSessionServer(runner, settings, key)
    stop_on_signals(asyncio.get_running_loop(), server.stop)
    await server.run(host, port)


def main() -> None:
    logging.basicConfig(
        level=logging.INFO, stream=sys.stderr, format=LOG_FORMAT, force=True
    )
    logging.getLogger("websockets").setLevel(logging.WARNING)

    model_dir = Path(os.environ["SELABAR_DEXTER_MODEL_DIR"]).resolve()
    host = os.environ.get("SELABAR_DEXTER_HOST", "127.0.0.1")
    port = int(os.environ.get("SELABAR_DEXTER_PORT", "8765"))
    device = os.environ.get("SELABAR_DEXTER_DEVICE", "cuda:0")

    scratch_root = model_dir.parent / ".ckpt_scratch"
    scratch_root.mkdir(parents=True, exist_ok=True)
    os.environ["TMP"] = str(scratch_root)
    os.environ["TEMP"] = str(scratch_root)

    settings = load_model_settings(model_dir / "model_settings.json")
    runner = OptimizedDexterRunner.load(model_dir, device, CAPTURE_SIZES)
    asyncio.run(_serve_async(runner, settings, read_key(), host, port))


if __name__ == "__main__":
    main()
"##;

pub fn parse_dexter_port(url: &str) -> u16 {
    url.trim()
        .trim_start_matches("ws://")
        .trim_start_matches("wss://")
        .split(['/', '?', '#'])
        .next()
        .and_then(|hp| hp.rsplit_once(':'))
        .and_then(|(_, p)| p.parse::<u16>().ok())
        .unwrap_or(8765)
}

fn sync_local_runner_script() {
    let script_path = DexterManager::local_runner_script();
    let needs_write = match std::fs::read_to_string(&script_path) {
        Ok(existing) => existing != LOCAL_RUNNER_SCRIPT,
        Err(_) => true,
    };
    if needs_write {
        if let Some(parent) = script_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&script_path, LOCAL_RUNNER_SCRIPT);
    }
}

/// Removes stale leftover `dexter_checkpoint_*` folders inside `temp_dir` left behind by
/// prior Dexter crashes or older runtime builds so system drive (`C:`) space isn't wasted.
pub fn cleanup_stale_temp_checkpoints_in(temp_dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(temp_dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with("dexter_checkpoint_") && std::fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Scans `%TEMP%`, `%TMP%`, and `std::env::temp_dir()` for stale `dexter_checkpoint_*` folders
/// and deletes them. Returns total directories removed.
pub fn cleanup_stale_temp_checkpoints() -> usize {
    let mut dirs: Vec<PathBuf> = vec![std::env::temp_dir()];
    for key in ["TEMP", "TMP"] {
        if let Ok(v) = std::env::var(key) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if !dirs.iter().any(|d| d == &p) {
                    dirs.push(p);
                }
            }
        }
    }
    let mut total = 0usize;
    for d in dirs {
        total += cleanup_stale_temp_checkpoints_in(&d);
    }
    if total > 0 {
        crate::backend::logfile::append(&format!(
            "[dexter] Membersihkan {} folder sementara dexter_checkpoint_* lama di TEMP.",
            total
        ));
    }
    total
}

fn read_server_log_error_tail(log_path: &Path) -> String {
    let Ok(raw) = std::fs::read_to_string(log_path) else {
        return String::new();
    };
    let tail: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .rev()
        .take(5)
        .collect();
    if let Some(err_line) = tail.iter().find(|l| {
        l.contains("Error:")
            || l.contains("Exception:")
            || l.contains("No space left")
            || l.contains("out of memory")
            || l.contains("CUDA")
    }) {
        err_line.chars().take(180).collect()
    } else {
        tail.first()
            .copied()
            .unwrap_or("")
            .chars()
            .take(180)
            .collect()
    }
}

pub fn parse_healthz_label(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body.trim()).ok()?;
    if v.get("ok").and_then(|b| b.as_bool()) != Some(true) {
        return None;
    }
    let model = v
        .get("model")
        .and_then(|s| s.as_str())
        .unwrap_or("dexter-1-0.8b");
    let dtype = v.get("dtype").and_then(|s| s.as_str()).unwrap_or("");
    let vram = v
        .get("vram_alloc_mb")
        .and_then(|n| n.as_f64())
        .unwrap_or(0.0);
    if !dtype.is_empty() && vram > 1.0 {
        Some(format!("{} · {} · {:.0} MB VRAM", model, dtype, vram))
    } else if !dtype.is_empty() {
        Some(format!("{} · {}", model, dtype))
    } else {
        Some(model.to_string())
    }
}

/// Fast non-intrusive HTTP `GET /healthz` probe for local SelaBar Dexter servers.
/// Never touches the WebSocket session slot and finishes in ~1-3 ms on loopback.
pub fn probe_healthz_http(server_url: &str, timeout: Duration) -> Option<String> {
    use std::io::{Read, Write};
    let clean = check_dexter_url(server_url).ok()?;
    let lower = clean.to_ascii_lowercase();
    if !lower.starts_with("ws://") {
        return None;
    }
    let after = &clean[5..];
    let authority = after.split(['/', '?', '#']).next()?;
    let (host, port) = split_host_port(authority, 80).ok()?;
    let addr = format!("{}:{}", host, port).to_socket_addrs().ok()?.next()?;
    let mut tcp = TcpStream::connect_timeout(&addr, timeout).ok()?;
    let _ = tcp.set_read_timeout(Some(timeout));
    let _ = tcp.set_write_timeout(Some(timeout));
    let req = format!(
        "GET /healthz HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n\r\n",
        host, port
    );
    tcp.write_all(req.as_bytes()).ok()?;
    let mut buf = Vec::with_capacity(512);
    let _ = tcp.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    if !text.starts_with("HTTP/1.1 200") && !text.starts_with("HTTP/1.0 200") {
        return None;
    }
    let body = text.split_once("\r\n\r\n")?.1;
    parse_healthz_label(body)
}

type UiNotifyList = Arc<Mutex<Vec<(UiSender, String, String)>>>;

pub struct DexterManager {
    active: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    server_starting: Arc<AtomicBool>,
    child: Arc<Mutex<Option<std::process::Child>>>,
    last_error: Arc<Mutex<String>>,
    ui_waiters: UiNotifyList,
}

impl Default for DexterManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DexterManager {
    fn drop(&mut self) {
        self.stop_local_server();
    }
}

impl DexterManager {
    pub fn new() -> Self {
        Self {
            active: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(AtomicBool::new(false)),
            server_starting: Arc::new(AtomicBool::new(false)),
            child: Arc::new(Mutex::new(None)),
            last_error: Arc::new(Mutex::new(String::new())),
            ui_waiters: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn base_dir() -> PathBuf {
        downloader::install_root().join("dexter")
    }

    pub fn model_dir() -> PathBuf {
        Self::base_dir().join("model")
    }

    pub fn server_dir() -> PathBuf {
        Self::base_dir().join("server")
    }

    pub fn server_project_dir() -> PathBuf {
        Self::server_dir().join("src").join("server")
    }

    pub fn server_venv_python() -> PathBuf {
        Self::server_project_dir()
            .join(".venv")
            .join("Scripts")
            .join("python.exe")
    }

    pub fn local_runner_script() -> PathBuf {
        Self::server_dir().join("run_local_server.py")
    }

    pub fn is_downloading(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn is_server_starting(&self) -> bool {
        self.server_starting.load(Ordering::SeqCst)
    }

    pub fn cancel_download(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn is_model_installed(&self) -> bool {
        let dir = Self::model_dir();
        let weights = dir.join("pretrained_model").join("model.safetensors");
        let cfg = dir.join("config.json");
        let ok_file = |p: &Path| {
            std::fs::metadata(p)
                .map(|m| m.is_file() && m.len() > 0)
                .unwrap_or(false)
        };
        ok_file(&weights) && ok_file(&cfg)
    }

    pub fn is_runtime_installed(&self) -> bool {
        Self::server_venv_python().is_file()
            && (Self::server_project_dir().join("dexter_server").is_dir()
                || Self::local_runner_script().is_file())
    }

    pub fn installed_size_mb(&self) -> f32 {
        let bytes = dir_size_bytes(&Self::model_dir());
        bytes as f32 / (1024.0 * 1024.0)
    }

    pub fn stop_local_server(&self) {
        reset_warm_connection();
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut ch) = guard.take() {
                let _ = ch.kill();
                let _ = ch.wait();
            }
        }
        self.server_starting.store(false, Ordering::SeqCst);
    }

    pub fn delete_model(&self) -> Result<(), String> {
        self.stop_local_server();
        let dir = Self::base_dir();
        if !dir.exists() {
            return Ok(());
        }
        std::fs::remove_dir_all(&dir)
            .map_err(|e| format!("Gagal menghapus instalasi Dexter: {}", e))
    }

    pub fn snapshot_status(&self, server_url: &str, api_key: &str) -> DexterStatusSnapshot {
        let gpu = detect_gpu_readiness();
        let model_installed = self.is_model_installed();
        let runtime_installed = self.is_runtime_installed();
        let server_starting = self.is_server_starting();
        let model_size_mb = if model_installed {
            self.installed_size_mb()
        } else {
            0.0
        };
        let url_ok = check_dexter_url(server_url).is_ok();
        let mut server_reachable = false;
        let mut server_model_label = String::new();
        if url_ok && (runtime_installed || !server_url.contains("127.0.0.1")) {
            if let Some(lbl) = probe_healthz_http(server_url, Duration::from_millis(350)) {
                server_reachable = true;
                server_model_label = lbl;
            } else if let Ok(lbl) = probe_server_with_timeout(server_url, api_key, Duration::from_millis(650)) {
                server_reachable = true;
                server_model_label = lbl;
            }
        }
        let last_err = self
            .last_error
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let status_msg = if self.is_downloading() {
            "Sedang mengunduh & menyiapkan Dexter-1 0.8B...".to_string()
        } else if server_reachable {
            format!("Server Dexter aktif ({})", server_model_label)
        } else if server_starting {
            "Sedang menyalakan server Dexter CUDA...".to_string()
        } else if !last_err.is_empty() {
            format!("Server Dexter gagal mulai: {}", last_err)
        } else if !url_ok {
            "URL server Dexter tidak valid (harus ws:// atau wss:// dengan path /ws).".to_string()
        } else if model_installed && runtime_installed {
            format!(
                "Model ({:.0} MB) & runtime CUDA siap — server belum menyala.",
                model_size_mb
            )
        } else if model_installed {
            format!(
                "Model terunduh ({:.0} MB), klik Siapkan Runtime agar langsung aktif.",
                model_size_mb
            )
        } else if gpu.suitable_for_dexter {
            "GPU siap — klik Install untuk pasang model & runtime otomatis.".to_string()
        } else {
            "Menggunakan Vision Cloud + UIA fallback.".to_string()
        };

        DexterStatusSnapshot {
            gpu,
            model_installed,
            model_size_mb,
            runtime_installed,
            server_starting,
            server_reachable,
            server_model_label,
            status_msg,
        }
    }

    pub fn probe_and_snapshot(&self, server_url: &str, api_key: &str) -> DexterStatusSnapshot {
        let mut snap = self.snapshot_status(server_url, api_key);
        if snap.server_reachable {
            return snap;
        }
        match probe_server(server_url, api_key) {
            Ok(label) => {
                snap.server_reachable = true;
                snap.server_model_label = label.clone();
                snap.status_msg = format!("Terhubung ke server Dexter: {}", label);
            }
            Err(err) => {
                snap.server_reachable = false;
                snap.status_msg = err;
            }
        }
        snap
    }

    /// 1-click full plug-and-play installer:
    /// 1) Downloads any missing HF model weights (`dexter/model`, skips existing files)
    /// 2) Installs `uv` + `Steelman-Labs/dexter` v0.1.3 CUDA venv (`dexter/server`)
    /// 3) Starts local `dexter-server` automatically & verifies WebSocket readiness!
    pub fn start_download(&self, ui: UiSender, rt: &tokio::runtime::Handle) {
        if self
            .active
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        self.cancel.store(false, Ordering::SeqCst);

        let active = Arc::clone(&self.active);
        let cancel = Arc::clone(&self.cancel);
        let server_starting = Arc::clone(&self.server_starting);
        let child_slot = Arc::clone(&self.child);
        let last_error = Arc::clone(&self.last_error);
        let ui_waiters = Arc::clone(&self.ui_waiters);
        rt.spawn(async move {
            let res = run_full_dexter_setup(
                &cancel,
                &ui,
                Arc::clone(&server_starting),
                Arc::clone(&child_slot),
                Arc::clone(&last_error),
                Arc::clone(&ui_waiters),
            )
            .await;
            active.store(false, Ordering::SeqCst);
            match res {
                Ok(msg) => ui.send(UiEvent::DexterDownloadFinished { ok: true, msg }),
                Err(DownloadErr::Cancelled) => ui.send(UiEvent::DexterDownloadFinished {
                    ok: false,
                    msg: "Instalasi Dexter dibatalkan.".to_string(),
                }),
                Err(DownloadErr::Failed(err)) => ui.send(UiEvent::DexterDownloadFinished {
                    ok: false,
                    msg: format!("Gagal menyiapkan Dexter: {}", err),
                }),
            }
            let tmp_mgr = DexterManager {
                active: Arc::clone(&active),
                cancel: Arc::clone(&cancel),
                server_starting: Arc::clone(&server_starting),
                child: Arc::clone(&child_slot),
                last_error: Arc::clone(&last_error),
                ui_waiters: Arc::clone(&ui_waiters),
            };
            let snap = tmp_mgr.snapshot_status("ws://127.0.0.1:8765/ws", "");
            // Prevent tmp_mgr Drop from killing the freshly started server!
            std::mem::forget(tmp_mgr);
            ui.send(UiEvent::DexterStatusUpdated(snap));
        });
    }

    pub fn ensure_local_server_running(&self, port: u16) -> Result<(), String> {
        self.ensure_local_server_running_with_ui(port, None)
    }

    pub fn ensure_local_server_running_with_ui(
        &self,
        port: u16,
        ui_notify: Option<(UiSender, String, String)>,
    ) -> Result<(), String> {
        let _ = cleanup_stale_temp_checkpoints();
        let url = format!("ws://127.0.0.1:{}/ws", port);
        if probe_healthz_http(&url, Duration::from_millis(300)).is_some()
            || probe_server_with_timeout(&url, "", Duration::from_millis(500)).is_ok()
        {
            self.server_starting.store(false, Ordering::SeqCst);
            if let Ok(mut e) = self.last_error.lock() {
                e.clear();
            }
            return Ok(());
        }
        if !self.is_model_installed() {
            return Err("Model Dexter-1 0.8B belum terpasang.".to_string());
        }
        if !self.is_runtime_installed() {
            return Err("Runtime server Dexter belum terpasang. Klik 'Siapkan Runtime' di Settings.".to_string());
        }
        sync_local_runner_script();
        if self.server_starting.load(Ordering::SeqCst) {
            if let Some(notify) = ui_notify {
                if let Ok(mut waiters) = self.ui_waiters.lock() {
                    waiters.push(notify);
                }
            }
            return Ok(());
        }
        // Probes above already proved the server is unreachable and not currently starting:
        // force-reap any lingering zombie/post-sleep CUDA child before spawning a fresh server.
        spawn_managed_local_server(
            port,
            Arc::clone(&self.active),
            Arc::clone(&self.cancel),
            Arc::clone(&self.server_starting),
            Arc::clone(&self.child),
            Arc::clone(&self.last_error),
            Arc::clone(&self.ui_waiters),
            ui_notify,
            true,
        )
    }

    pub fn try_launch_local_server(&self, port: u16) -> Result<(), String> {
        self.ensure_local_server_running(port)
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_managed_local_server(
    port: u16,
    active: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    server_starting: Arc<AtomicBool>,
    child_slot: Arc<Mutex<Option<std::process::Child>>>,
    last_error: Arc<Mutex<String>>,
    ui_waiters: UiNotifyList,
    ui_notify: Option<(UiSender, String, String)>,
    force_respawn_unresponsive: bool,
) -> Result<(), String> {
    let _ = cleanup_stale_temp_checkpoints();
    sync_local_runner_script();
    let py = DexterManager::server_venv_python();
    let script = DexterManager::local_runner_script();
    let model_dir = DexterManager::model_dir();
    if !py.is_file() || !script.is_file() {
        return Err("Runtime Python/CUDA Dexter tidak lengkap.".to_string());
    }

    let log_path = DexterManager::base_dir().join("server.log");
    let scratch_dir = DexterManager::base_dir().join(".ckpt_scratch");
    let _ = std::fs::create_dir_all(&scratch_dir);

    if let Ok(mut guard) = child_slot.lock() {
        if let Some(mut ch) = guard.take() {
            match ch.try_wait() {
                Ok(None) if !force_respawn_unresponsive => {
                    *guard = Some(ch);
                    return Ok(());
                }
                Ok(None) => {
                    crate::backend::logfile::append(
                        "[dexter] Proses Dexter lama tidak merespons (kemungkinan pasca-sleep/CUDA reset); memulai ulang server...",
                    );
                    reset_warm_connection();
                    let _ = ch.kill();
                    let _ = ch.wait();
                }
                _ => {}
            }
        }
        let stderr_cfg = std::fs::File::create(&log_path)
            .map(std::process::Stdio::from)
            .unwrap_or_else(|_| std::process::Stdio::null());
        let stdout_cfg = std::process::Stdio::null();

        if let Ok(mut err_g) = last_error.lock() {
            err_g.clear();
        }
        server_starting.store(true, Ordering::SeqCst);
        let child = std::process::Command::new(&py)
            .arg(&script)
            .current_dir(DexterManager::server_project_dir())
            .env("SELABAR_DEXTER_MODEL_DIR", &model_dir)
            .env("SELABAR_DEXTER_HOST", "127.0.0.1")
            .env("SELABAR_DEXTER_PORT", port.to_string())
            .env("SELABAR_DEXTER_DEVICE", "cuda:0")
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTORCH_CUDA_ALLOC_CONF", "max_split_size_mb:128")
            .env("TMP", &scratch_dir)
            .env("TEMP", &scratch_dir)
            .stdout(stdout_cfg)
            .stderr(stderr_cfg)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| {
                server_starting.store(false, Ordering::SeqCst);
                let msg = format!("Gagal menjalankan server Dexter: {}", e);
                if let Ok(mut err_g) = last_error.lock() {
                    *err_g = msg.clone();
                }
                msg
            })?;
        *guard = Some(child);
    }

    // Monitor server readiness & early crashes (every 500ms up to 120s for cold post-reboot disk IO) and push live UI updates.
    let flag = Arc::clone(&server_starting);
    let child_mon = Arc::clone(&child_slot);
    let err_mon = Arc::clone(&last_error);
    let active_mon = Arc::clone(&active);
    let cancel_mon = Arc::clone(&cancel);
    let waiters_mon = Arc::clone(&ui_waiters);
    std::thread::spawn(move || {
        let url = format!("ws://127.0.0.1:{}/ws", port);
        let mut ready = false;
        let mut stopped_explicitly = false;
        let mut crashed_msg: Option<String> = None;
        for _ in 0..240 {
            std::thread::sleep(Duration::from_millis(500));
            if probe_healthz_http(&url, Duration::from_millis(350)).is_some()
                || probe_server_with_timeout(&url, "", Duration::from_millis(600)).is_ok()
            {
                ready = true;
                break;
            }
            if let Ok(mut guard) = child_mon.lock() {
                if let Some(ch) = guard.as_mut() {
                    if let Ok(Some(status)) = ch.try_wait() {
                        let tail = read_server_log_error_tail(&log_path);
                        let msg = if tail.is_empty() {
                            format!("Proses Dexter berhenti (exit {:?}).", status.code())
                        } else {
                            tail
                        };
                        crashed_msg = Some(msg);
                        *guard = None;
                        break;
                    }
                } else {
                    // Server was explicitly stopped.
                    stopped_explicitly = true;
                    break;
                }
            }
        }
        flag.store(false, Ordering::SeqCst);
        if ready {
            if let Ok(mut err_g) = err_mon.lock() {
                err_g.clear();
            }
            crate::backend::logfile::append(&format!(
                "[dexter] Server CUDA lokal siap di 127.0.0.1:{}",
                port
            ));
        } else if let Some(msg) = crashed_msg {
            if let Ok(mut err_g) = err_mon.lock() {
                *err_g = msg.clone();
            }
            crate::backend::logfile::append(&format!("[dexter] Startup gagal: {}", msg));
        } else if !stopped_explicitly {
            let msg = "Timeout 120 detik menunggu server Dexter CUDA siap.".to_string();
            if let Ok(mut err_g) = err_mon.lock() {
                *err_g = msg.clone();
            }
            crate::backend::logfile::append(&format!("[dexter] {}", msg));
        }

        let mut all_notifiers: Vec<(UiSender, String, String)> = Vec::new();
        if let Some(n) = ui_notify {
            all_notifiers.push(n);
        }
        if let Ok(mut w) = waiters_mon.lock() {
            all_notifiers.extend(w.drain(..));
        }
        if !all_notifiers.is_empty() {
            let tmp_mgr = DexterManager {
                active: active_mon,
                cancel: cancel_mon,
                server_starting: flag,
                child: child_mon,
                last_error: err_mon,
                ui_waiters: waiters_mon,
            };
            for (ui, notify_url, notify_key) in all_notifiers {
                let snap = tmp_mgr.snapshot_status(&notify_url, &notify_key);
                ui.send(UiEvent::DexterStatusUpdated(snap));
            }
            std::mem::forget(tmp_mgr);
        }
    });
    Ok(())
}

fn locate_existing_uv() -> Option<PathBuf> {
    if let Ok(out) = std::process::Command::new("where.exe")
        .arg("uv")
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout);
            if let Some(first) = s.lines().map(str::trim).find(|l| !l.is_empty()) {
                let p = PathBuf::from(first);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    let mut candidates = vec![DexterManager::base_dir().join("bin").join("uv.exe")];
    if let Ok(up) = std::env::var("USERPROFILE") {
        candidates.push(PathBuf::from(&up).join(".local").join("bin").join("uv.exe"));
        candidates.push(PathBuf::from(&up).join(".cargo").join("bin").join("uv.exe"));
    }
    if let Ok(la) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(&la).join("hermes").join("bin").join("uv.exe"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn extract_zip_archive(zip_path: &Path, dst_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst_dir).map_err(|e| format!("buat folder ekstrak: {}", e))?;
    let tar_exe = if Path::new(r"C:\Windows\System32\tar.exe").is_file() {
        r"C:\Windows\System32\tar.exe"
    } else {
        "tar.exe"
    };
    let ok = std::process::Command::new(tar_exe)
        .args(["-xf"])
        .arg(zip_path)
        .args(["-C"])
        .arg(dst_dir)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if ok {
        return Ok(());
    }
    let ps = format!(
        "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
        zip_path.to_string_lossy().replace('\'', "''"),
        dst_dir.to_string_lossy().replace('\'', "''"),
    );
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Expand-Archive gagal: {}", e))?;
    if !out.status.success() {
        return Err("Gagal mengekstrak arsip zip.".to_string());
    }
    Ok(())
}

async fn ensure_uv_binary(
    client: &reqwest::Client,
    cancel: &AtomicBool,
    ui: &UiSender,
) -> Result<PathBuf, DownloadErr> {
    if let Some(p) = locate_existing_uv() {
        return Ok(p);
    }
    ui.send(UiEvent::DexterDownloadProgress {
        stage: "Mengunduh runtime installer (uv)...".to_string(),
        downloaded_mb: 0.0,
        total_mb: 15.0,
        pct: 0.55,
    });
    let bin_dir = DexterManager::base_dir().join("bin");
    tokio::fs::create_dir_all(&bin_dir)
        .await
        .map_err(|e| DownloadErr::Failed(format!("buat folder bin: {}", e)))?;
    let zip_path = bin_dir.join("uv.zip");
    let _ = download_single_file(
        client,
        UV_WIN_ZIP_URL,
        &zip_path,
        "Mengunduh uv...",
        0,
        15 * 1024 * 1024,
        cancel,
        ui,
    )
    .await?;
    let zc = zip_path.clone();
    let bc = bin_dir.clone();
    tokio::task::spawn_blocking(move || extract_zip_archive(&zc, &bc))
        .await
        .map_err(|e| DownloadErr::Failed(e.to_string()))?
        .map_err(DownloadErr::Failed)?;
    let _ = tokio::fs::remove_file(&zip_path).await;
    locate_existing_uv()
        .ok_or_else(|| DownloadErr::Failed("uv.exe tidak ditemukan setelah ekstrak.".to_string()))
}

async fn run_full_dexter_setup(
    cancel: &AtomicBool,
    ui: &UiSender,
    server_starting: Arc<AtomicBool>,
    child_slot: Arc<Mutex<Option<std::process::Child>>>,
    last_error: Arc<Mutex<String>>,
    ui_waiters: UiNotifyList,
) -> Result<String, DownloadErr> {
    // 1. Download missing HF weights (instant skip when already downloaded!)
    let _model_msg = run_dexter_download(cancel, ui).await?;
    if cancel.load(Ordering::SeqCst) {
        return Err(DownloadErr::Cancelled);
    }

    let client = reqwest::Client::builder()
        .user_agent("SelaBar/0.3")
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| DownloadErr::Failed(format!("init HTTP client: {}", e)))?;

    // 2. Ensure Dexter CUDA runtime venv is installed
    if !DexterManager::server_venv_python().is_file() || !DexterManager::local_runner_script().is_file() {
        let uv_bin = ensure_uv_binary(&client, cancel, ui).await?;
        if cancel.load(Ordering::SeqCst) {
            return Err(DownloadErr::Cancelled);
        }

        ui.send(UiEvent::DexterDownloadProgress {
            stage: "Mengunduh kode dexter-server v0.1.3...".to_string(),
            downloaded_mb: 0.0,
            total_mb: 1.0,
            pct: 0.65,
        });
        let srv_dir = DexterManager::server_dir();
        let tmp_extract = DexterManager::base_dir().join("tmp_dexter_src");
        let zip_path = DexterManager::base_dir().join("dexter-src.zip");
        let _ = tokio::fs::remove_dir_all(&tmp_extract).await;
        let _ = download_single_file(
            &client,
            DEXTER_SERVER_ZIP_URL,
            &zip_path,
            "Mengunduh dexter-server...",
            0,
            1024 * 1024,
            cancel,
            ui,
        )
        .await?;

        let zc = zip_path.clone();
        let tc = tmp_extract.clone();
        let sc = srv_dir.clone();
        tokio::task::spawn_blocking(move || -> Result<(), String> {
            extract_zip_archive(&zc, &tc)?;
            let _ = std::fs::remove_file(&zc);
            // Find extracted root folder (e.g. dexter-0.1.3)
            let repo_root = std::fs::read_dir(&tc)
                .map_err(|e| e.to_string())?
                .flatten()
                .map(|e| e.path())
                .find(|p| p.is_dir() && p.join("src").join("server").is_dir())
                .ok_or_else(|| "Folder src/server tidak ditemukan di arsip Dexter.".to_string())?;
            if sc.exists() {
                let _ = std::fs::remove_dir_all(&sc);
            }
            std::fs::create_dir_all(sc.join("src")).map_err(|e| e.to_string())?;
            copy_dir_recursive(&repo_root.join("src").join("interfaces"), &sc.join("src").join("interfaces"))?;
            copy_dir_recursive(&repo_root.join("src").join("server"), &sc.join("src").join("server"))?;
            std::fs::write(sc.join("run_local_server.py"), LOCAL_RUNNER_SCRIPT)
                .map_err(|e| format!("tulis run_local_server.py: {}", e))?;
            let _ = std::fs::remove_dir_all(&tc);
            Ok(())
        })
        .await
        .map_err(|e| DownloadErr::Failed(e.to_string()))?
        .map_err(DownloadErr::Failed)?;

        if cancel.load(Ordering::SeqCst) {
            return Err(DownloadErr::Cancelled);
        }

        ui.send(UiEvent::DexterDownloadProgress {
            stage: "Memasang PyTorch CUDA & dexter-server (butuh beberapa menit)...".to_string(),
            downloaded_mb: 0.0,
            total_mb: 0.0,
            pct: 0.78,
        });
        let proj_dir = DexterManager::server_project_dir();
        let sync_res = tokio::task::spawn_blocking(move || {
            std::process::Command::new(&uv_bin)
                .args(["sync", "--python", "3.13", "--no-dev"])
                .current_dir(&proj_dir)
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .map_err(|e| format!("uv sync gagal dijalankan: {}", e))
        })
        .await
        .map_err(|e| DownloadErr::Failed(e.to_string()))?
        .map_err(DownloadErr::Failed)?;

        if !sync_res.status.success() {
            let err_tail = String::from_utf8_lossy(&sync_res.stderr);
            let short: String = err_tail
                .lines()
                .rev()
                .take(4)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(" | ");
            return Err(DownloadErr::Failed(format!(
                "uv sync gagal: {}",
                short.chars().take(240).collect::<String>()
            )));
        }
    }

    // 3. Auto-start local server & wait briefly for CUDA warmup
    ui.send(UiEvent::DexterDownloadProgress {
        stage: "Menyalakan server Dexter-1 0.8B (CUDA)...".to_string(),
        downloaded_mb: 0.0,
        total_mb: 0.0,
        pct: 0.92,
    });
    let ss = Arc::clone(&server_starting);
    let cs = Arc::clone(&child_slot);
    let le = Arc::clone(&last_error);
    let uw = Arc::clone(&ui_waiters);
    let ui_c = ui.clone();
    tokio::task::spawn_blocking(move || {
        spawn_managed_local_server(
            8765,
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            ss,
            cs,
            le,
            uw,
            Some((ui_c, "ws://127.0.0.1:8765/ws".to_string(), String::new())),
            true,
        )
    })
        .await
        .map_err(|e| DownloadErr::Failed(e.to_string()))?
        .map_err(DownloadErr::Failed)?;

    let mut ready_lbl = String::new();
    for _ in 0..45 {
        if cancel.load(Ordering::SeqCst) {
            return Err(DownloadErr::Cancelled);
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        if let Ok(lbl) = tokio::task::spawn_blocking(|| {
            probe_healthz_http("ws://127.0.0.1:8765/ws", Duration::from_millis(400))
                .ok_or_else(String::new)
                .or_else(|_| {
                    probe_server_with_timeout("ws://127.0.0.1:8765/ws", "", Duration::from_millis(700))
                })
        })
        .await
        .unwrap_or(Err(String::new()))
        {
            ready_lbl = lbl;
            break;
        }
    }

    ui.send(UiEvent::DexterDownloadProgress {
        stage: "Selesai".to_string(),
        downloaded_mb: 0.0,
        total_mb: 0.0,
        pct: 1.0,
    });

    if !ready_lbl.is_empty() {
        Ok(format!("Dexter-1 0.8B aktif & siap pakai ({}).", ready_lbl))
    } else {
        Ok("Dexter-1 0.8B terpasang & server sedang memuat model CUDA di latar belakang.".to_string())
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("mkdir {:?}: {}", dst, e))?;
    for entry in std::fs::read_dir(src).map_err(|e| format!("readdir {:?}: {}", src, e))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if sp.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else {
            std::fs::copy(&sp, &dp).map_err(|e| format!("copy {:?}: {}", sp, e))?;
        }
    }
    Ok(())
}

fn dir_size_bytes(root: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    total = total.saturating_add(meta.len());
                }
            }
        }
    }
    total
}

enum DownloadErr {
    Cancelled,
    Failed(String),
}

async fn run_dexter_download(cancel: &AtomicBool, ui: &UiSender) -> Result<String, DownloadErr> {
    let model_dir = DexterManager::model_dir();
    tokio::fs::create_dir_all(&model_dir)
        .await
        .map_err(|e| DownloadErr::Failed(format!("buat folder model: {}", e)))?;

    let client = reqwest::Client::builder()
        .user_agent("SelaBar/0.3")
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| DownloadErr::Failed(format!("init HTTP client: {}", e)))?;

    // Approximate fallback size for Dexter-1 0.8B safetensors + processor (~1750 MB).
    let approx_total_bytes: u64 = 1750 * 1024 * 1024;
    let mut file_sizes: Vec<u64> = vec![0; DEXTER_MODEL_FILES.len()];

    // Pre-fetch Content-Length via HEAD where available (best-effort) for accurate progress.
    let mut known_total: u64 = 0;
    for (idx, rel) in DEXTER_MODEL_FILES.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            return Err(DownloadErr::Cancelled);
        }
        let url = format!("{}{}", DEXTER_HF_BASE, rel);
        if let Ok(resp) = client.head(&url).send().await {
            if resp.status().is_success() {
                if let Some(len) = resp.content_length() {
                    file_sizes[idx] = len;
                    known_total = known_total.saturating_add(len);
                }
            }
        }
    }
    let total_expected = if known_total > 0 {
        known_total
    } else {
        approx_total_bytes
    };
    let total_mb = total_expected as f32 / (1024.0 * 1024.0);

    let mut cumulative_done: u64 = 0;
    let file_count = DEXTER_MODEL_FILES.len();

    for (idx, rel) in DEXTER_MODEL_FILES.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            return Err(DownloadErr::Cancelled);
        }

        let dest = model_dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| DownloadErr::Failed(format!("buat subfolder: {}", e)))?;
        }

        // Resume-friendly: skip already complete files when remote size matches (or non-empty config).
        if let Ok(meta) = tokio::fs::metadata(&dest).await {
            if meta.is_file()
                && meta.len() > 0
                && (file_sizes[idx] == 0 || meta.len() == file_sizes[idx])
            {
                cumulative_done = cumulative_done.saturating_add(meta.len());
                let dl_mb = cumulative_done as f32 / (1024.0 * 1024.0);
                let pct = (dl_mb / total_mb.max(1.0)).clamp(0.0, 0.99);
                ui.send(UiEvent::DexterDownloadProgress {
                    stage: format!("({}/{}) {}", idx + 1, file_count, rel),
                    downloaded_mb: dl_mb,
                    total_mb,
                    pct,
                });
                continue;
            }
        }

        let part_path = dest.with_extension("part");
        let url = format!("{}{}", DEXTER_HF_BASE, rel);
        let stage = format!("({}/{}) {}", idx + 1, file_count, rel);

        let file_bytes = download_single_file(
            &client,
            &url,
            &part_path,
            &stage,
            cumulative_done,
            total_expected,
            cancel,
            ui,
        )
        .await?;

        replace_file_atomic(&part_path, &dest)
            .map_err(|e| DownloadErr::Failed(format!("simpan {}: {}", rel, e)))?;
        cumulative_done = cumulative_done.saturating_add(file_bytes);
    }

    let final_mb = cumulative_done as f32 / (1024.0 * 1024.0);
    ui.send(UiEvent::DexterDownloadProgress {
        stage: "Selesai".to_string(),
        downloaded_mb: final_mb,
        total_mb: total_mb.max(final_mb),
        pct: 1.0,
    });

    Ok(format!(
        "Model Dexter-1 0.8B selesai diunduh ({:.1} MB).",
        final_mb
    ))
}

#[allow(clippy::too_many_arguments)]
async fn download_single_file(
    client: &reqwest::Client,
    url: &str,
    part_path: &Path,
    stage: &str,
    base_bytes: u64,
    total_expected: u64,
    cancel: &AtomicBool,
    ui: &UiSender,
) -> Result<u64, DownloadErr> {
    let mut last_err = String::new();
    for attempt in 1..=3 {
        if cancel.load(Ordering::SeqCst) {
            return Err(DownloadErr::Cancelled);
        }
        match download_single_file_once(
            client,
            url,
            part_path,
            stage,
            base_bytes,
            total_expected,
            cancel,
            ui,
        )
        .await
        {
            Ok(bytes) => return Ok(bytes),
            Err(DownloadErr::Cancelled) => return Err(DownloadErr::Cancelled),
            Err(DownloadErr::Failed(e)) => {
                last_err = e;
                let _ = tokio::fs::remove_file(part_path).await;
                if attempt < 3 {
                    tokio::time::sleep(Duration::from_millis(900 * attempt as u64)).await;
                }
            }
        }
    }
    Err(DownloadErr::Failed(last_err))
}

#[allow(clippy::too_many_arguments)]
async fn download_single_file_once(
    client: &reqwest::Client,
    url: &str,
    part_path: &Path,
    stage: &str,
    base_bytes: u64,
    total_expected: u64,
    cancel: &AtomicBool,
    ui: &UiSender,
) -> Result<u64, DownloadErr> {
    let mut resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| DownloadErr::Failed(format!("koneksi: {}", e)))?;

    if !resp.status().is_success() {
        return Err(DownloadErr::Failed(format!(
            "HTTP {} saat mengunduh {}",
            resp.status().as_u16(),
            stage
        )));
    }

    let content_len = resp.content_length().unwrap_or(0);
    let mut file = tokio::fs::File::create(part_path)
        .await
        .map_err(|e| DownloadErr::Failed(format!("buat file sementara: {}", e)))?;

    let total_mb = (total_expected.max(base_bytes + content_len)) as f32 / (1024.0 * 1024.0);
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now() - Duration::from_millis(200);

    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| DownloadErr::Failed(format!("baca stream: {}", e)))?
    {
        if cancel.load(Ordering::SeqCst) {
            drop(file);
            let _ = tokio::fs::remove_file(part_path).await;
            return Err(DownloadErr::Cancelled);
        }
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(part_path).await;
            return Err(DownloadErr::Failed(format!("tulis data: {}", e)));
        }
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if last_emit.elapsed() >= Duration::from_millis(120) {
            last_emit = Instant::now();
            let dl_mb = (base_bytes + downloaded) as f32 / (1024.0 * 1024.0);
            let pct = if total_mb > 0.01 {
                (dl_mb / total_mb).clamp(0.0, 0.99)
            } else {
                0.0
            };
            ui.send(UiEvent::DexterDownloadProgress {
                stage: stage.to_string(),
                downloaded_mb: dl_mb,
                total_mb,
                pct,
            });
        }
    }

    if let Err(e) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(part_path).await;
        return Err(DownloadErr::Failed(format!("flush file: {}", e)));
    }
    drop(file);

    if downloaded == 0 || (content_len > 0 && downloaded < content_len) {
        let _ = tokio::fs::remove_file(part_path).await;
        return Err(DownloadErr::Failed(format!(
            "unduhan terpotong ({} / {} byte)",
            downloaded, content_len
        )));
    }

    Ok(downloaded)
}

fn replace_file_atomic(src: &Path, dst: &Path) -> Result<(), String> {
    let mut last_err = String::new();
    for attempt in 0..5 {
        if dst.exists() {
            let _ = std::fs::remove_file(dst);
        }
        match std::fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e.to_string();
                std::thread::sleep(Duration::from_millis(150 * (attempt + 1) as u64));
            }
        }
    }
    std::fs::copy(src, dst)
        .map_err(|e| format!("rename gagal ({}); copy gagal: {}", last_err, e))?;
    let _ = std::fs::remove_file(src);
    Ok(())
}

// ---------------------------------------------------------------------------
// URL Validation (never leaks secrets/userinfo in error messages)
// ---------------------------------------------------------------------------

pub fn check_dexter_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("URL server Dexter kosong.".to_string());
    }

    let lower = trimmed.to_ascii_lowercase();
    let (scheme_len, is_tls) = if lower.starts_with("wss://") {
        (6, true)
    } else if lower.starts_with("ws://") {
        (5, false)
    } else {
        return Err("URL server Dexter harus diawali ws:// atau wss://.".to_string());
    };

    let rest = &trimmed[scheme_len..];
    let path_start = rest
        .find(['/', '?', '#'])
        .unwrap_or(rest.len());
    let authority = &rest[..path_start];
    let tail = &rest[path_start..];

    if authority.contains('@') {
        return Err("URL server Dexter tidak boleh berisi kredensial (userinfo).".to_string());
    }

    let host = if authority.starts_with('[') {
        match authority.find(']') {
            Some(end) => &authority[..=end],
            None => return Err("Host IPv6 pada URL Dexter tidak valid.".to_string()),
        }
    } else {
        authority.split(':').next().unwrap_or("")
    };

    if host.trim().is_empty() || host.contains(char::is_whitespace) {
        return Err("Host pada URL server Dexter tidak valid.".to_string());
    }

    if let Some(port_part) = if authority.starts_with('[') {
        let end = authority.find(']').unwrap_or(0);
        authority[end + 1..].strip_prefix(':')
    } else {
        authority.split_once(':').map(|(_, p)| p)
    } {
        if port_part.is_empty() || port_part.parse::<u16>().is_err() {
            return Err("Port pada URL server Dexter tidak valid.".to_string());
        }
    }

    let path_only = tail.split(['?', '#']).next().unwrap_or("");
    if path_only != "/ws" {
        return Err("Path URL server Dexter harus /ws.".to_string());
    }

    let scheme = if is_tls { "wss" } else { "ws" };
    Ok(format!("{}://{}{}", scheme, authority, tail))
}

// ---------------------------------------------------------------------------
// Minimal Self-Contained MessagePack Codec
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum MpVal {
    Nil,
    Bool(bool),
    UInt(u64),
    Int(i64),
    F32(f32),
    F64(f64),
    Str(String),
    Bin(Vec<u8>),
    Array(Vec<MpVal>),
    Map(Vec<(MpVal, MpVal)>),
}

impl MpVal {
    pub fn get(&self, key: &str) -> Option<&MpVal> {
        match self {
            MpVal::Map(entries) => entries.iter().find_map(|(k, v)| match k {
                MpVal::Str(s) if s == key => Some(v),
                _ => None,
            }),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            MpVal::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            MpVal::F32(v) => Some(*v as f64),
            MpVal::F64(v) => Some(*v),
            MpVal::UInt(v) => Some(*v as f64),
            MpVal::Int(v) => Some(*v as f64),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            MpVal::UInt(v) => Some(*v),
            MpVal::Int(v) if *v >= 0 => Some(*v as u64),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            MpVal::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[MpVal]> {
        match self {
            MpVal::Array(a) => Some(a.as_slice()),
            _ => None,
        }
    }
}

pub fn mp_encode(val: &MpVal) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    mp_encode_into(val, &mut out);
    out
}

fn mp_encode_into(val: &MpVal, out: &mut Vec<u8>) {
    match val {
        MpVal::Nil => out.push(0xC0),
        MpVal::Bool(false) => out.push(0xC2),
        MpVal::Bool(true) => out.push(0xC3),
        MpVal::UInt(u) => {
            if *u <= 0x7F {
                out.push(*u as u8);
            } else if *u <= u8::MAX as u64 {
                out.push(0xCC);
                out.push(*u as u8);
            } else if *u <= u16::MAX as u64 {
                out.push(0xCD);
                out.extend_from_slice(&(*u as u16).to_be_bytes());
            } else if *u <= u32::MAX as u64 {
                out.push(0xCE);
                out.extend_from_slice(&(*u as u32).to_be_bytes());
            } else {
                out.push(0xCF);
                out.extend_from_slice(&u.to_be_bytes());
            }
        }
        MpVal::Int(i) => {
            if *i >= 0 {
                mp_encode_into(&MpVal::UInt(*i as u64), out);
            } else if *i >= -32 {
                out.push(*i as u8);
            } else if *i >= i8::MIN as i64 {
                out.push(0xD0);
                out.push(*i as u8);
            } else if *i >= i16::MIN as i64 {
                out.push(0xD1);
                out.extend_from_slice(&(*i as i16).to_be_bytes());
            } else if *i >= i32::MIN as i64 {
                out.push(0xD2);
                out.extend_from_slice(&(*i as i32).to_be_bytes());
            } else {
                out.push(0xD3);
                out.extend_from_slice(&i.to_be_bytes());
            }
        }
        MpVal::F32(f) => {
            out.push(0xCA);
            out.extend_from_slice(&f.to_be_bytes());
        }
        MpVal::F64(f) => {
            out.push(0xCB);
            out.extend_from_slice(&f.to_be_bytes());
        }
        MpVal::Str(s) => {
            let b = s.as_bytes();
            let len = b.len();
            if len <= 31 {
                out.push(0xA0 | len as u8);
            } else if len <= u8::MAX as usize {
                out.push(0xD9);
                out.push(len as u8);
            } else if len <= u16::MAX as usize {
                out.push(0xDA);
                out.extend_from_slice(&(len as u16).to_be_bytes());
            } else {
                out.push(0xDB);
                out.extend_from_slice(&(len as u32).to_be_bytes());
            }
            out.extend_from_slice(b);
        }
        MpVal::Bin(b) => {
            let len = b.len();
            if len <= u8::MAX as usize {
                out.push(0xC4);
                out.push(len as u8);
            } else if len <= u16::MAX as usize {
                out.push(0xC5);
                out.extend_from_slice(&(len as u16).to_be_bytes());
            } else {
                out.push(0xC6);
                out.extend_from_slice(&(len as u32).to_be_bytes());
            }
            out.extend_from_slice(b);
        }
        MpVal::Array(items) => {
            let len = items.len();
            if len <= 15 {
                out.push(0x90 | len as u8);
            } else if len <= u16::MAX as usize {
                out.push(0xDC);
                out.extend_from_slice(&(len as u16).to_be_bytes());
            } else {
                out.push(0xDD);
                out.extend_from_slice(&(len as u32).to_be_bytes());
            }
            for item in items {
                mp_encode_into(item, out);
            }
        }
        MpVal::Map(entries) => {
            let len = entries.len();
            if len <= 15 {
                out.push(0x80 | len as u8);
            } else if len <= u16::MAX as usize {
                out.push(0xDE);
                out.extend_from_slice(&(len as u16).to_be_bytes());
            } else {
                out.push(0xDF);
                out.extend_from_slice(&(len as u32).to_be_bytes());
            }
            for (k, v) in entries {
                mp_encode_into(k, out);
                mp_encode_into(v, out);
            }
        }
    }
}

pub fn mp_decode(bytes: &[u8]) -> Result<MpVal, String> {
    let mut pos = 0usize;
    mp_decode_at(bytes, &mut pos, 0)
}

fn mp_take<'a>(bytes: &'a [u8], pos: &mut usize, n: usize) -> Result<&'a [u8], String> {
    let end = pos
        .checked_add(n)
        .ok_or_else(|| "MessagePack overflow.".to_string())?;
    if end > bytes.len() {
        return Err("MessagePack terpotong.".to_string());
    }
    let slice = &bytes[*pos..end];
    *pos = end;
    Ok(slice)
}

fn mp_decode_at(bytes: &[u8], pos: &mut usize, depth: u8) -> Result<MpVal, String> {
    if depth > 32 {
        return Err("MessagePack terlalu dalam.".to_string());
    }
    let tag = mp_take(bytes, pos, 1)?[0];
    match tag {
        0x00..=0x7F => Ok(MpVal::UInt(tag as u64)),
        0x80..=0x8F => mp_decode_map(bytes, pos, (tag & 0x0F) as usize, depth + 1),
        0x90..=0x9F => mp_decode_array(bytes, pos, (tag & 0x0F) as usize, depth + 1),
        0xA0..=0xBF => mp_decode_str(bytes, pos, (tag & 0x1F) as usize),
        0xC0 => Ok(MpVal::Nil),
        0xC2 => Ok(MpVal::Bool(false)),
        0xC3 => Ok(MpVal::Bool(true)),
        0xC4 => {
            let n = mp_take(bytes, pos, 1)?[0] as usize;
            Ok(MpVal::Bin(mp_take(bytes, pos, n)?.to_vec()))
        }
        0xC5 => {
            let b = mp_take(bytes, pos, 2)?;
            let n = u16::from_be_bytes([b[0], b[1]]) as usize;
            Ok(MpVal::Bin(mp_take(bytes, pos, n)?.to_vec()))
        }
        0xC6 => {
            let b = mp_take(bytes, pos, 4)?;
            let n = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
            Ok(MpVal::Bin(mp_take(bytes, pos, n)?.to_vec()))
        }
        0xCA => {
            let b = mp_take(bytes, pos, 4)?;
            Ok(MpVal::F32(f32::from_be_bytes([b[0], b[1], b[2], b[3]])))
        }
        0xCB => {
            let b = mp_take(bytes, pos, 8)?;
            Ok(MpVal::F64(f64::from_be_bytes([
                b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
            ])))
        }
        0xCC => Ok(MpVal::UInt(mp_take(bytes, pos, 1)?[0] as u64)),
        0xCD => {
            let b = mp_take(bytes, pos, 2)?;
            Ok(MpVal::UInt(u16::from_be_bytes([b[0], b[1]]) as u64))
        }
        0xCE => {
            let b = mp_take(bytes, pos, 4)?;
            Ok(MpVal::UInt(u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64))
        }
        0xCF => {
            let b = mp_take(bytes, pos, 8)?;
            Ok(MpVal::UInt(u64::from_be_bytes([
                b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
            ])))
        }
        0xD0 => Ok(MpVal::Int((mp_take(bytes, pos, 1)?[0] as i8) as i64)),
        0xD1 => {
            let b = mp_take(bytes, pos, 2)?;
            Ok(MpVal::Int(i16::from_be_bytes([b[0], b[1]]) as i64))
        }
        0xD2 => {
            let b = mp_take(bytes, pos, 4)?;
            Ok(MpVal::Int(i32::from_be_bytes([b[0], b[1], b[2], b[3]]) as i64))
        }
        0xD3 => {
            let b = mp_take(bytes, pos, 8)?;
            Ok(MpVal::Int(i64::from_be_bytes([
                b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
            ])))
        }
        0xD9 => {
            let n = mp_take(bytes, pos, 1)?[0] as usize;
            mp_decode_str(bytes, pos, n)
        }
        0xDA => {
            let b = mp_take(bytes, pos, 2)?;
            let n = u16::from_be_bytes([b[0], b[1]]) as usize;
            mp_decode_str(bytes, pos, n)
        }
        0xDB => {
            let b = mp_take(bytes, pos, 4)?;
            let n = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
            mp_decode_str(bytes, pos, n)
        }
        0xDC => {
            let b = mp_take(bytes, pos, 2)?;
            let n = u16::from_be_bytes([b[0], b[1]]) as usize;
            mp_decode_array(bytes, pos, n, depth + 1)
        }
        0xDD => {
            let b = mp_take(bytes, pos, 4)?;
            let n = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
            mp_decode_array(bytes, pos, n, depth + 1)
        }
        0xDE => {
            let b = mp_take(bytes, pos, 2)?;
            let n = u16::from_be_bytes([b[0], b[1]]) as usize;
            mp_decode_map(bytes, pos, n, depth + 1)
        }
        0xDF => {
            let b = mp_take(bytes, pos, 4)?;
            let n = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
            mp_decode_map(bytes, pos, n, depth + 1)
        }
        0xE0..=0xFF => Ok(MpVal::Int((tag as i8) as i64)),
        other => Err(format!("Tag MessagePack tidak didukung: 0x{:02X}", other)),
    }
}

fn mp_decode_str(bytes: &[u8], pos: &mut usize, len: usize) -> Result<MpVal, String> {
    let raw = mp_take(bytes, pos, len)?;
    let s = std::str::from_utf8(raw)
        .map_err(|_| "String MessagePack bukan UTF-8 valid.".to_string())?;
    Ok(MpVal::Str(s.to_string()))
}

fn mp_decode_array(
    bytes: &[u8],
    pos: &mut usize,
    len: usize,
    depth: u8,
) -> Result<MpVal, String> {
    let mut out = Vec::with_capacity(len.min(1024));
    for _ in 0..len {
        out.push(mp_decode_at(bytes, pos, depth)?);
    }
    Ok(MpVal::Array(out))
}

fn mp_decode_map(
    bytes: &[u8],
    pos: &mut usize,
    len: usize,
    depth: u8,
) -> Result<MpVal, String> {
    let mut out = Vec::with_capacity(len.min(1024));
    for _ in 0..len {
        let k = mp_decode_at(bytes, pos, depth)?;
        let v = mp_decode_at(bytes, pos, depth)?;
        out.push((k, v));
    }
    Ok(MpVal::Map(out))
}

fn mp_kv(k: &str, v: MpVal) -> (MpVal, MpVal) {
    (MpVal::Str(k.to_string()), v)
}

// ---------------------------------------------------------------------------
// Protocol 106 Message Helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum DexterServerMsg {
    ServerConfig {
        model: String,
        fps: f32,
        latency_ms: f32,
    },
    ViewSet {
        x: i32,
        y: i32,
        w: u32,
        h: u32,
    },
    WarmupDone,
    SessionReady,
    SessionEnded,
    ObsAck,
    Actions {
        actions: Vec<[f32; 5]>,
        step_status: String,
        inference_ms: f32,
    },
    Error {
        message: String,
    },
    Other {
        msg_type: String,
    },
}

fn mp_rect(x: i32, y: i32, w: u32, h: u32) -> MpVal {
    MpVal::Map(vec![
        mp_kv("x", MpVal::Int(x as i64)),
        mp_kv("y", MpVal::Int(y as i64)),
        mp_kv("w", MpVal::UInt(w as u64)),
        mp_kv("h", MpVal::UInt(h as u64)),
    ])
}

pub fn encode_config_msg() -> Vec<u8> {
    mp_encode(&MpVal::Map(vec![
        mp_kv("type", MpVal::Str("config".to_string())),
        mp_kv("protocol_version", MpVal::UInt(PROTOCOL_VERSION)),
        mp_kv("package_version", MpVal::Str(env!("CARGO_PKG_VERSION").to_string())),
        mp_kv("platform", MpVal::Str("windows".to_string())),
        mp_kv("features", MpVal::Array(Vec::new())),
    ]))
}

pub fn encode_view_msg(x: i32, y: i32, w: u32, h: u32) -> Vec<u8> {
    let rect = mp_rect(x, y, w, h);
    mp_encode(&MpVal::Map(vec![
        mp_kv("type", MpVal::Str("view".to_string())),
        mp_kv("display", rect.clone()),
        mp_kv("wanted", rect),
    ]))
}

pub fn encode_warmup_msg(jpeg: &[u8]) -> Vec<u8> {
    mp_encode(&MpVal::Map(vec![
        mp_kv("type", MpVal::Str("warmup".to_string())),
        mp_kv("frame", MpVal::Bin(jpeg.to_vec())),
    ]))
}

pub fn encode_session_begin(sid: &str) -> Vec<u8> {
    mp_encode(&MpVal::Map(vec![
        mp_kv("type", MpVal::Str("session_begin".to_string())),
        mp_kv("session_id", MpVal::Str(sid.to_string())),
    ]))
}

pub fn encode_instruction(sid: &str, text: &str, frame_id: u64) -> Vec<u8> {
    mp_encode(&MpVal::Map(vec![
        mp_kv("type", MpVal::Str("instruction".to_string())),
        mp_kv("session_id", MpVal::Str(sid.to_string())),
        mp_kv("text", MpVal::Str(text.to_string())),
        mp_kv("frame_id", MpVal::UInt(frame_id)),
    ]))
}

pub fn encode_obs(
    sid: &str,
    jpeg: &[u8],
    state5: [f32; 5],
    frame_id: u64,
    t: f64,
    request: bool,
) -> Vec<u8> {
    let state_arr = state5.iter().map(|&v| MpVal::F32(v)).collect();
    mp_encode(&MpVal::Map(vec![
        mp_kv("type", MpVal::Str("obs".to_string())),
        mp_kv("session_id", MpVal::Str(sid.to_string())),
        mp_kv("frame", MpVal::Bin(jpeg.to_vec())),
        mp_kv("state", MpVal::Array(state_arr)),
        mp_kv("frame_id", MpVal::UInt(frame_id)),
        mp_kv("t", MpVal::F64(t)),
        mp_kv("request", MpVal::Bool(request)),
    ]))
}

pub fn encode_session_end(sid: &str) -> Vec<u8> {
    mp_encode(&MpVal::Map(vec![
        mp_kv("type", MpVal::Str("session_end".to_string())),
        mp_kv("session_id", MpVal::Str(sid.to_string())),
    ]))
}

pub fn decode_server_msg(bytes: &[u8]) -> Result<DexterServerMsg, String> {
    let val = mp_decode(bytes)?;
    let msg_type = val
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    match msg_type.as_str() {
        "server_config" => {
            let model = val
                .get("model")
                .or_else(|| val.get("model_name"))
                .and_then(|v| v.as_str())
                .unwrap_or("Dexter")
                .to_string();
            let fps = val
                .get("control_hz")
                .or_else(|| val.get("fps"))
                .or_else(|| val.get("hz"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as f32;
            let latency_ms = val
                .get("latency_ms")
                .or_else(|| val.get("inference_ms"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as f32;
            Ok(DexterServerMsg::ServerConfig {
                model,
                fps,
                latency_ms,
            })
        }
        "view_set" => {
            let cap = val
                .get("capture")
                .ok_or_else(|| "view_set tidak memiliki field capture.".to_string())?;
            let x = cap.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
            let y = cap.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
            let w = cap.get("w").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let h = cap.get("h").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            if w == 0 || h == 0 {
                return Err("Dimensi capture view_set tidak valid.".to_string());
            }
            Ok(DexterServerMsg::ViewSet { x, y, w, h })
        }
        "view_refused" => {
            let message = val
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("View ditolak server Dexter.")
                .to_string();
            Ok(DexterServerMsg::Error { message })
        }
        "warmup_done" => Ok(DexterServerMsg::WarmupDone),
        "session_ready" => Ok(DexterServerMsg::SessionReady),
        "session_ended" => Ok(DexterServerMsg::SessionEnded),
        "obs_ack" => Ok(DexterServerMsg::ObsAck),
        "actions" => {
            let mut actions = Vec::new();
            let arr_opt = val
                .get("rows")
                .or_else(|| val.get("actions"))
                .and_then(|v| v.as_array());
            if let Some(arr) = arr_opt {
                for row in arr {
                    if let Some(nums) = row.as_array() {
                        let mut a = [0.0f32; 5];
                        for (i, slot) in a.iter_mut().enumerate() {
                            if let Some(n) = nums.get(i).and_then(|v| v.as_f64()) {
                                *slot = n as f32;
                            }
                        }
                        actions.push(a);
                    }
                }
            }
            // Prefer exact `pointer_xy` readout from our upgraded server when present.
            if let Some(pxy) = val.get("pointer_xy").and_then(|v| v.as_array()) {
                if let (Some(px), Some(py)) = (
                    pxy.first().and_then(|v| v.as_f64()),
                    pxy.get(1).and_then(|v| v.as_f64()),
                ) {
                    if let Some(last) = actions.last_mut() {
                        last[0] = px as f32;
                        last[1] = py as f32;
                    } else {
                        actions.push([px as f32, py as f32, 0.0, 0.0, 0.0]);
                    }
                }
            }
            let step_status = val
                .get("step_status")
                .or_else(|| val.get("status"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let inference_ms = val
                .get("inference_ms")
                .or_else(|| val.get("latency_ms"))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0) as f32;
            Ok(DexterServerMsg::Actions {
                actions,
                step_status,
                inference_ms,
            })
        }
        "error" => {
            let message = val
                .get("message")
                .or_else(|| val.get("error"))
                .and_then(|v| v.as_str())
                .unwrap_or("Kesalahan server Dexter.")
                .to_string();
            Ok(DexterServerMsg::Error { message })
        }
        _ => Ok(DexterServerMsg::Other { msg_type }),
    }
}

// ---------------------------------------------------------------------------
// WebSocket Client (probe_server & point_target)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DexterPointOutcome {
    pub x: i32,
    pub y: i32,
    pub left_click: bool,
    pub right_click: bool,
    pub scroll: f32,
    pub step_status: String,
    pub inference_ms: f32,
}

fn connect_dexter_ws_timeout(
    url: &str,
    api_key: &str,
    connect_timeout: Duration,
    io_timeout: Duration,
) -> Result<WebSocket<MaybeTlsStream<TcpStream>>, String> {
    let clean_url = check_dexter_url(url)?;
    let lower = clean_url.to_ascii_lowercase();
    let is_tls = lower.starts_with("wss://");
    let after_scheme = if is_tls { &clean_url[6..] } else { &clean_url[5..] };
    let path_start = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..path_start];

    let (host, port) = split_host_port(authority, if is_tls { 443 } else { 80 })?;
    let addr = format!("{}:{}", host, port)
        .to_socket_addrs()
        .map_err(|_| "Gagal resolve host server Dexter.".to_string())?
        .next()
        .ok_or_else(|| "Alamat server Dexter tidak ditemukan.".to_string())?;

    let tcp = TcpStream::connect_timeout(&addr, connect_timeout)
        .map_err(|_| "Tidak dapat terhubung ke server Dexter (timeout/refused).".to_string())?;
    let _ = tcp.set_read_timeout(Some(io_timeout));
    let _ = tcp.set_write_timeout(Some(io_timeout));
    let _ = tcp.set_nodelay(true);

    let stream = if is_tls {
        let connector = native_tls::TlsConnector::new()
            .map_err(|_| "Gagal menginisialisasi TLS untuk koneksi Dexter.".to_string())?;
        let tls = connector
            .connect(&host, tcp)
            .map_err(|_| "Handshake TLS ke server Dexter gagal.".to_string())?;
        MaybeTlsStream::NativeTls(tls)
    } else {
        MaybeTlsStream::Plain(tcp)
    };

    let mut req = clean_url
        .into_client_request()
        .map_err(|_| "Gagal membangun request WebSocket Dexter.".to_string())?;
    let key_trimmed = api_key.trim();
    if !key_trimmed.is_empty() {
        let val_str = format!("Bearer {}", key_trimmed);
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(b"authorization"),
            HeaderValue::from_str(&val_str),
        ) {
            req.headers_mut().insert(hn, hv);
        }
    }

    let (ws, _) = tungstenite::client(req, stream)
        .map_err(|_| "Handshake WebSocket server Dexter gagal.".to_string())?;
    Ok(ws)
}

fn split_host_port(authority: &str, default_port: u16) -> Result<(String, u16), String> {
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest
            .find(']')
            .ok_or_else(|| "Host IPv6 tidak valid.".to_string())?;
        let host = rest[..end].to_string();
        let tail = &rest[end + 1..];
        let port = if let Some(p) = tail.strip_prefix(':') {
            p.parse::<u16>()
                .map_err(|_| "Port server Dexter tidak valid.".to_string())?
        } else {
            default_port
        };
        Ok((host, port))
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|_| "Port server Dexter tidak valid.".to_string())?;
        Ok((h.to_string(), port))
    } else {
        Ok((authority.to_string(), default_port))
    }
}

fn read_next_binary_msg(
    ws: &mut WebSocket<MaybeTlsStream<TcpStream>>,
    deadline: Instant,
) -> Result<DexterServerMsg, String> {
    while Instant::now() < deadline {
        match ws.read() {
            Ok(Message::Binary(bin)) => return decode_server_msg(&bin),
            Ok(Message::Ping(payload)) => {
                let _ = ws.send(Message::Pong(payload));
            }
            Ok(Message::Pong(_)) | Ok(Message::Text(_)) => continue,
            Ok(Message::Close(frame_opt)) => {
                if let Some(cf) = frame_opt {
                    let r = cf.reason.trim();
                    if !r.is_empty() {
                        return Err(format!("Koneksi server Dexter ditutup ({}).", r));
                    }
                }
                return Err("Koneksi server Dexter ditutup.".to_string());
            }
            Ok(_) => continue,
            Err(_) => {
                return Err("Gagal membaca respons server Dexter (timeout/koneksi).".to_string());
            }
        }
    }
    Err("Timeout menunggu respons server Dexter.".to_string())
}

pub fn probe_server(url: &str, api_key: &str) -> Result<String, String> {
    probe_server_with_timeout(url, api_key, WS_CONNECT_TIMEOUT)
}

pub fn probe_server_with_timeout(
    url: &str,
    api_key: &str,
    timeout: Duration,
) -> Result<String, String> {
    let mut ws = connect_dexter_ws_timeout(url, api_key, timeout, timeout.max(Duration::from_secs(2)))?;
    let started = Instant::now();
    ws.send(Message::Binary(encode_config_msg().into()))
        .map_err(|_| "Gagal mengirim config ke server Dexter.".to_string())?;

    let deadline = Instant::now() + timeout.max(Duration::from_secs(2));
    let msg = read_next_binary_msg(&mut ws, deadline)?;
    let _ = ws.close(None);

    let rtt_ms = started.elapsed().as_secs_f32() * 1000.0;
    match msg {
        DexterServerMsg::ServerConfig {
            model,
            fps,
            latency_ms,
        } => {
            let shown_ms = if latency_ms > 0.0 {
                latency_ms
            } else {
                rtt_ms
            };
            if fps > 0.0 {
                Ok(format!("{} · {:.0} Hz · {:.0} ms", model, fps, shown_ms))
            } else {
                Ok(format!("{} · {:.0} ms", model, shown_ms))
            }
        }
        DexterServerMsg::Error { message } => Err(message),
        _ => Err("Respons awal server Dexter bukan server_config.".to_string()),
    }
}

pub fn map_norm_to_screen(nx: f32, ny: f32, screen_rect: (i32, i32, i32, i32)) -> (i32, i32) {
    let (rx, ry, rw, rh) = screen_rect;
    let cx = nx.clamp(0.0, 1.0);
    let cy = ny.clamp(0.0, 1.0);
    let x = rx + (cx * (rw - 1).max(0) as f32).round() as i32;
    let y = ry + (cy * (rh - 1).max(0) as f32).round() as i32;
    (x, y)
}

pub fn cursor_norm_for_rect(
    cursor_px: (i32, i32),
    screen_rect: (i32, i32, i32, i32),
) -> Option<(f32, f32)> {
    let (rx, ry, rw, rh) = screen_rect;
    if rw <= 0 || rh <= 0 {
        return None;
    }
    let (px, py) = cursor_px;
    if px < rx || py < ry || px >= rx + rw || py >= ry + rh {
        return None;
    }
    let nx = ((px - rx) as f32 / (rw - 1).max(1) as f32).clamp(0.0, 1.0);
    let ny = ((py - ry) as f32 / (rh - 1).max(1) as f32).clamp(0.0, 1.0);
    Some((nx, ny))
}

fn current_cursor_norm(screen_rect: (i32, i32, i32, i32)) -> Option<(f32, f32)> {
    let _px = crate::backend::screen_ring::PhysicalPixels::enter();
    let mut pt = windows::Win32::Foundation::POINT::default();
    let ok = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt).is_ok() };
    if ok {
        cursor_norm_for_rect((pt.x, pt.y), screen_rect)
    } else {
        None
    }
}

fn prepare_capture_jpeg(
    frame_jpeg: &[u8],
    cap_w: u32,
    cap_h: u32,
    cursor_norm: Option<(f32, f32)>,
) -> Result<Vec<u8>, String> {
    let dyn_img = image::load_from_memory(frame_jpeg)
        .map_err(|e| format!("Gagal decode frame layar untuk Dexter: {}", e))?;
    let mut rgb = if dyn_img.width() == cap_w && dyn_img.height() == cap_h {
        dyn_img.to_rgb8()
    } else {
        image::imageops::resize(
            &dyn_img.to_rgb8(),
            cap_w,
            cap_h,
            image::imageops::FilterType::Triangle,
        )
    };
    let (w, h) = rgb.dimensions();

    // Draw cursor arrow ONLY at the real OS cursor position so it never pollutes dead center (0.5, 0.5).
    if let Some((nx, ny)) = cursor_norm {
        let cx = (nx.clamp(0.0, 1.0) * (w.saturating_sub(1)) as f32).round() as i32;
        let cy = (ny.clamp(0.0, 1.0) * (h.saturating_sub(1)) as f32).round() as i32;
        let arrow: &[(i32, i32, bool)] = &[
            (0, 0, true), (0, 1, true), (1, 1, true), (0, 2, true), (1, 2, false),
            (2, 2, true), (0, 3, true), (1, 3, false), (2, 3, false), (3, 3, true),
            (0, 4, true), (1, 4, false), (2, 4, false), (3, 4, false), (4, 4, true),
            (0, 5, true), (1, 5, false), (2, 5, false), (3, 5, false), (4, 5, false),
            (5, 5, true), (0, 6, true), (1, 6, false), (2, 6, true), (3, 6, true),
            (4, 6, true), (0, 7, true), (1, 7, true), (3, 7, true), (4, 7, true),
            (0, 8, true), (4, 8, true), (5, 8, true),
        ];
        for &(dx, dy, is_border) in arrow {
            let px = cx + dx;
            let py = cy + dy;
            if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                let color = if is_border {
                    image::Rgb([0u8, 0u8, 0u8])
                } else {
                    image::Rgb([255u8, 255u8, 255u8])
                };
                rgb.put_pixel(px as u32, py as u32, color);
            }
        }
    }

    let mut out = Vec::with_capacity(frame_jpeg.len().max(32 * 1024));
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 80);
    encoder
        .write_image(&rgb, w, h, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("Gagal encode JPEG Dexter: {}", e))?;
    Ok(out)
}

struct WarmDexterSession {
    url: String,
    req_w: u32,
    req_h: u32,
    cap_w: u32,
    cap_h: u32,
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
}

static WARM_DEXTER: std::sync::OnceLock<Mutex<Option<WarmDexterSession>>> =
    std::sync::OnceLock::new();

fn warm_dexter_slot() -> &'static Mutex<Option<WarmDexterSession>> {
    WARM_DEXTER.get_or_init(|| Mutex::new(None))
}

/// Drops any cached warm WebSocket connection to the Dexter server (ported from DeskDive pattern).
pub fn reset_warm_connection() {
    if let Ok(mut guard) = warm_dexter_slot().lock() {
        if let Some(mut warm) = guard.take() {
            let _ = warm.ws.close(None);
        }
    }
}

fn begin_dexter_session(
    ws: &mut WebSocket<MaybeTlsStream<TcpStream>>,
    sid: &str,
    timeout: Duration,
) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    ws.send(Message::Binary(encode_session_begin(sid).into()))
        .map_err(|_| "Gagal memulai sesi Dexter.".to_string())?;
    loop {
        match read_next_binary_msg(ws, deadline)? {
            DexterServerMsg::SessionReady => return Ok(()),
            DexterServerMsg::Error { message } => return Err(message),
            _ => continue,
        }
    }
}

fn open_and_warmup_dexter(
    url: &str,
    api_key: &str,
    frame_jpeg: &[u8],
    rw: u32,
    rh: u32,
    cursor_norm: Option<(f32, f32)>,
) -> Result<(WarmDexterSession, Vec<u8>), String> {
    let mut ws = connect_dexter_ws_timeout(url, api_key, WS_CONNECT_TIMEOUT, WS_WARMUP_TIMEOUT)?;
    let deadline = Instant::now() + WS_IO_TIMEOUT;

    // 1. config -> server_config
    ws.send(Message::Binary(encode_config_msg().into()))
        .map_err(|_| "Gagal mengirim config Dexter.".to_string())?;
    match read_next_binary_msg(&mut ws, deadline)? {
        DexterServerMsg::ServerConfig { .. } => {}
        DexterServerMsg::Error { message } => return Err(message),
        _ => return Err("Handshake config Dexter tidak valid.".to_string()),
    }

    // 2. view -> view_set (capture dimensions chosen by server)
    ws.send(Message::Binary(encode_view_msg(0, 0, rw, rh).into()))
        .map_err(|_| "Gagal mengirim view Dexter.".to_string())?;
    let (_cap_x, _cap_y, cap_w, cap_h) = match read_next_binary_msg(&mut ws, deadline)? {
        DexterServerMsg::ViewSet { x, y, w, h } => (x, y, w, h),
        DexterServerMsg::Error { message } => return Err(message),
        other => return Err(format!("Respons view Dexter tidak valid: {:?}", other)),
    };

    // 3. Resize frame to exact server capture dimensions & draw real OS cursor (if inside screen_rect)
    let prepared_jpeg = prepare_capture_jpeg(frame_jpeg, cap_w, cap_h, cursor_norm)?;

    // 4. warmup -> warmup_done (first call runs one CUDA probe forward pass)
    ws.send(Message::Binary(encode_warmup_msg(&prepared_jpeg).into()))
        .map_err(|_| "Gagal mengirim warmup Dexter.".to_string())?;
    let warmup_deadline = Instant::now() + WS_WARMUP_TIMEOUT;
    loop {
        match read_next_binary_msg(&mut ws, warmup_deadline)? {
            DexterServerMsg::WarmupDone => break,
            DexterServerMsg::Error { message } => return Err(message),
            _ => continue,
        }
    }

    Ok((
        WarmDexterSession {
            url: url.to_string(),
            req_w: rw,
            req_h: rh,
            cap_w,
            cap_h,
            ws,
        },
        prepared_jpeg,
    ))
}

pub fn format_dexter_instruction(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    let first_word = t
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    const VERBS: &[&str] = &[
        "click", "tap", "select", "press", "type", "open", "scroll", "hover", "move", "focus",
        "drag", "check", "uncheck", "toggle", "choose", "pick", "klik", "tekan", "pilih", "buka",
        "ketik",
    ];
    if VERBS.contains(&first_word.as_str()) {
        t.to_string()
    } else {
        format!("Click on {t}")
    }
}

/// Requests a fast pointer coordinate from Dexter-1 0.8B, keeping the WebSocket connection warm
/// across consecutive calls (DeskDive pattern) so repeat calls skip connect/config/view/warmup.
pub fn point_target(
    url: &str,
    api_key: &str,
    frame_jpeg: &[u8],
    screen_rect: (i32, i32, i32, i32),
    instruction: &str,
) -> Result<DexterPointOutcome, String> {
    let (_rx, _ry, rw_i, rh_i) = screen_rect;
    if rw_i <= 0 || rh_i <= 0 {
        return Err("Dimensi layar untuk Dexter tidak valid.".to_string());
    }
    let rw = rw_i as u32;
    let rh = rh_i as u32;
    let cursor_norm = current_cursor_norm(screen_rect);

    let sid = format!(
        "sb-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );

    // Try reusing a warm connection first if URL and display dimensions match.
    // Use a snappy 3s timeout on the cached WS so stale post-sleep sockets fail fast and reconnect.
    let cached = warm_dexter_slot().lock().ok().and_then(|mut g| g.take());
    let (mut session, prepared_jpeg) = if let Some(mut warm) = cached {
        if warm.url == url && warm.req_w == rw && warm.req_h == rh {
            match begin_dexter_session(&mut warm.ws, &sid, Duration::from_secs(3)) {
                Ok(()) => {
                    let jpg = prepare_capture_jpeg(frame_jpeg, warm.cap_w, warm.cap_h, cursor_norm)?;
                    (warm, jpg)
                }
                Err(_) => {
                    let _ = warm.ws.close(None);
                    let (mut fresh, jpg) =
                        open_and_warmup_dexter(url, api_key, frame_jpeg, rw, rh, cursor_norm)?;
                    begin_dexter_session(&mut fresh.ws, &sid, WS_IO_TIMEOUT)?;
                    (fresh, jpg)
                }
            }
        } else {
            let _ = warm.ws.close(None);
            let (mut fresh, jpg) =
                open_and_warmup_dexter(url, api_key, frame_jpeg, rw, rh, cursor_norm)?;
            begin_dexter_session(&mut fresh.ws, &sid, WS_IO_TIMEOUT)?;
            (fresh, jpg)
        }
    } else {
        let (mut fresh, jpg) =
            open_and_warmup_dexter(url, api_key, frame_jpeg, rw, rh, cursor_norm)?;
        begin_dexter_session(&mut fresh.ws, &sid, WS_IO_TIMEOUT)?;
        (fresh, jpg)
    };

    let io_deadline = Instant::now() + WS_IO_TIMEOUT;

    // Dexter-1 0.8B is trained on action instructions ("Click on ..."); wrapping bare noun
    // labels ("Gmail", "OpenAI 2", "Type a message") improves zero-shot pointer accuracy.
    let dexter_instr = format_dexter_instruction(instruction);

    // instruction (frame_id=0) + obs (frame_id=1, request=true)
    if session
        .ws
        .send(Message::Binary(encode_instruction(&sid, &dexter_instr, 0).into()))
        .is_err()
    {
        let _ = session.ws.close(None);
        return Err("Gagal mengirim instruksi Dexter.".to_string());
    }

    let (state_x, state_y) = cursor_norm.unwrap_or((0.0, 0.0));
    let started = Instant::now();
    if session
        .ws
        .send(Message::Binary(
            encode_obs(&sid, &prepared_jpeg, [state_x, state_y, 0.0, 0.0, 0.0], 1, 0.0, true)
                .into(),
        ))
        .is_err()
    {
        let _ = session.ws.close(None);
        return Err("Gagal mengirim frame obs Dexter.".to_string());
    }

    let outcome = loop {
        match read_next_binary_msg(&mut session.ws, io_deadline) {
            Ok(DexterServerMsg::ObsAck) => continue,
            Ok(DexterServerMsg::Actions {
                actions,
                step_status,
                inference_ms,
            }) => {
                // DeskDive pattern: use the terminal row (`actions.last()`, enriched with exact `pointer_xy`
                // when provided by our server) rather than the first intermediate glide step.
                let target_row = actions.last().copied().unwrap_or([0.5, 0.5, 0.0, 0.0, 0.0]);
                let first_row = actions.first().copied().unwrap_or(target_row);
                let (x, y) = map_norm_to_screen(target_row[0], target_row[1], screen_rect);
                let shown_ms = if inference_ms > 0.0 {
                    inference_ms
                } else {
                    started.elapsed().as_secs_f32() * 1000.0
                };
                break Ok(DexterPointOutcome {
                    x,
                    y,
                    left_click: first_row[2] >= 0.5 || target_row[2] >= 0.5,
                    right_click: first_row[3] >= 0.5 || target_row[3] >= 0.5,
                    scroll: first_row[4],
                    step_status,
                    inference_ms: shown_ms,
                });
            }
            Ok(DexterServerMsg::Error { message }) => break Err(message),
            Err(e) => break Err(e),
            _ => continue,
        }
    };

    // Cleanly close the session while keeping the WebSocket warm if `session_ended` arrives.
    let mut keep_warm = outcome.is_ok()
        && session
            .ws
            .send(Message::Binary(encode_session_end(&sid).into()))
            .is_ok();
    if keep_warm {
        let end_deadline = Instant::now() + Duration::from_secs(2);
        keep_warm = false;
        while Instant::now() < end_deadline {
            match read_next_binary_msg(&mut session.ws, end_deadline) {
                Ok(DexterServerMsg::SessionEnded) => {
                    keep_warm = true;
                    break;
                }
                Ok(DexterServerMsg::ObsAck) | Ok(DexterServerMsg::Actions { .. }) => continue,
                _ => break,
            }
        }
    }
    if keep_warm {
        if let Ok(mut guard) = warm_dexter_slot().lock() {
            *guard = Some(session);
        }
    } else {
        let _ = session.ws.close(None);
    }
    outcome
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_readiness_classification() {
        let rtx4060 = classify_gpu_readiness("NVIDIA GeForce RTX 4060", 0x10DE, 8188, true);
        assert_eq!(rtx4060.vendor, "NVIDIA");
        assert!(rtx4060.recommended);
        assert!(rtx4060.suitable_for_dexter);

        let rtx2050 = classify_gpu_readiness("NVIDIA GeForce RTX 2050", 0x10DE, 2048, true);
        assert_eq!(rtx2050.vendor, "NVIDIA");
        assert!(!rtx2050.recommended);
        assert!(!rtx2050.suitable_for_dexter);

        let rtx_border = classify_gpu_readiness("NVIDIA GeForce GTX 1650", 0x10DE, 3072, true);
        assert!(!rtx_border.recommended);
        assert!(rtx_border.suitable_for_dexter);

        let intel = classify_gpu_readiness("Intel Iris Xe Graphics", 0x8086, 128, false);
        assert_eq!(intel.vendor, "Intel");
        assert!(!intel.recommended);
        assert!(!intel.suitable_for_dexter);
        assert!(intel.reason.contains("Vision Cloud"));

        let amd = classify_gpu_readiness("AMD Radeon RX 7600", 0x1002, 8192, false);
        assert_eq!(amd.vendor, "AMD");
        assert!(!amd.recommended);
        assert!(!amd.suitable_for_dexter);
    }

    #[test]
    fn dexter_url_validation() {
        assert_eq!(
            check_dexter_url("ws://127.0.0.1:8765/ws").unwrap(),
            "ws://127.0.0.1:8765/ws"
        );
        assert_eq!(
            check_dexter_url("wss://dexter.example.com/ws").unwrap(),
            "wss://dexter.example.com/ws"
        );
        assert!(check_dexter_url("http://127.0.0.1:8765/ws").is_err());
        assert!(check_dexter_url("ws://127.0.0.1:8765/").is_err());
        assert!(check_dexter_url("ws://127.0.0.1:8765").is_err());
        let err = check_dexter_url("wss://user:supersecret@dexter.example.com/ws").unwrap_err();
        assert!(!err.contains("supersecret"));
    }

    #[test]
    fn msgpack_roundtrip_protocol_106() {
        let cfg = encode_config_msg();
        let dec = mp_decode(&cfg).unwrap();
        assert_eq!(dec.get("type").and_then(|v| v.as_str()), Some("config"));
        assert_eq!(dec.get("protocol_version").and_then(|v| v.as_u64()), Some(106));
        assert_eq!(dec.get("platform").and_then(|v| v.as_str()), Some("windows"));
        assert!(dec.get("package_version").and_then(|v| v.as_str()).is_some());
        assert!(dec.get("features").and_then(|v| v.as_array()).is_some());

        let view = encode_view_msg(0, 0, 1920, 1080);
        let view_dec = mp_decode(&view).unwrap();
        assert_eq!(view_dec.get("type").and_then(|v| v.as_str()), Some("view"));
        assert_eq!(
            view_dec.get("display").and_then(|v| v.get("w")).and_then(|v| v.as_u64()),
            Some(1920)
        );
        assert_eq!(
            view_dec.get("wanted").and_then(|v| v.get("h")).and_then(|v| v.as_u64()),
            Some(1080)
        );

        let wu = encode_warmup_msg(&[0xFF, 0xD8]);
        let wu_dec = mp_decode(&wu).unwrap();
        assert_eq!(wu_dec.get("type").and_then(|v| v.as_str()), Some("warmup"));
        assert!(wu_dec.get("frame").is_some());

        let obs = encode_obs("sid-1", &[0xFF, 0xD8, 0xFF, 0xD9], [0.25, 0.75, 1.0, 0.0, -0.5], 7, 1.25, true);
        let obs_dec = mp_decode(&obs).unwrap();
        assert_eq!(obs_dec.get("type").and_then(|v| v.as_str()), Some("obs"));
        assert!(obs_dec.get("frame").is_some());
        assert_eq!(obs_dec.get("frame_id").and_then(|v| v.as_u64()), Some(7));
        assert_eq!(obs_dec.get("request").and_then(|v| v.as_bool()), Some(true));
        let st = obs_dec.get("state").and_then(|v| v.as_array()).unwrap();
        assert_eq!(st.len(), 5);
        assert!((st[0].as_f64().unwrap() - 0.25).abs() < 1e-5);
        assert!((st[4].as_f64().unwrap() - (-0.5)).abs() < 1e-5);

        let sc_bin = mp_encode(&MpVal::Map(vec![
            mp_kv("type", MpVal::Str("server_config".to_string())),
            mp_kv("control_hz", MpVal::UInt(10)),
            mp_kv("model", MpVal::Str("Dexter-1-0.8B".to_string())),
        ]));
        match decode_server_msg(&sc_bin).unwrap() {
            DexterServerMsg::ServerConfig { model, fps, .. } => {
                assert_eq!(model, "Dexter-1-0.8B");
                assert!((fps - 10.0).abs() < 1e-3);
            }
            other => panic!("unexpected server_config: {:?}", other),
        }

        let vs_bin = mp_encode(&MpVal::Map(vec![
            mp_kv("type", MpVal::Str("view_set".to_string())),
            mp_kv("capture", mp_rect(0, 0, 1366, 768)),
        ]));
        assert_eq!(
            decode_server_msg(&vs_bin).unwrap(),
            DexterServerMsg::ViewSet { x: 0, y: 0, w: 1366, h: 768 }
        );

        let actions_bin = mp_encode(&MpVal::Map(vec![
            mp_kv("type", MpVal::Str("actions".to_string())),
            mp_kv(
                "rows",
                MpVal::Array(vec![MpVal::Array(vec![
                    MpVal::F32(0.4),
                    MpVal::F32(0.6),
                    MpVal::F32(1.0),
                    MpVal::F32(0.0),
                    MpVal::F32(0.0),
                ])]),
            ),
            mp_kv("step_status", MpVal::Str("complete".to_string())),
            mp_kv("inference_ms", MpVal::F32(38.5)),
        ]));
        match decode_server_msg(&actions_bin).unwrap() {
            DexterServerMsg::Actions {
                actions,
                step_status,
                inference_ms,
            } => {
                assert_eq!(actions.len(), 1);
                assert!((actions[0][0] - 0.4).abs() < 1e-5);
                assert!((actions[0][1] - 0.6).abs() < 1e-5);
                assert_eq!(step_status, "complete");
                assert!((inference_ms - 38.5).abs() < 1e-3);
            }
            other => panic!("unexpected decoded msg: {:?}", other),
        }
    }

    #[test]
    fn coordinate_mapping_and_cursor_norm() {
        assert_eq!(map_norm_to_screen(0.0, 0.0, (0, 0, 1920, 1200)), (0, 0));
        assert_eq!(map_norm_to_screen(1.0, 1.0, (0, 0, 1920, 1200)), (1919, 1199));
        assert_eq!(map_norm_to_screen(0.5, 0.5, (0, 0, 1920, 1200)), (960, 600));
        assert_eq!(map_norm_to_screen(-0.2, 1.5, (100, 50, 1001, 501)), (100, 550));

        assert_eq!(cursor_norm_for_rect((0, 0), (0, 0, 1920, 1200)), Some((0.0, 0.0)));
        assert_eq!(cursor_norm_for_rect((1919, 1199), (0, 0, 1920, 1200)), Some((1.0, 1.0)));
        assert_eq!(cursor_norm_for_rect((960, 48), (0, 0, 1920, 1200)).map(|(x, y)| ((x * 100.0).round(), (y * 100.0).round())), Some((50.0, 4.0)));
        assert_eq!(cursor_norm_for_rect((1920, 100), (0, 0, 1920, 1200)), None);
        assert_eq!(cursor_norm_for_rect((-5, 100), (0, 0, 1920, 1200)), None);
    }

    #[test]
    fn parses_dexter_port_healthz_and_pointer_xy_override() {
        assert_eq!(parse_dexter_port("ws://127.0.0.1:8765/ws"), 8765);
        assert_eq!(parse_dexter_port("ws://127.0.0.1:9911/ws"), 9911);
        assert_eq!(parse_dexter_port("wss://dexter.example.com/ws"), 8765);

        assert_eq!(
            parse_healthz_label(r#"{"ok":true,"model":"dexter-1-0.8b","dtype":"bfloat16","vram_alloc_mb":2147.2}"#),
            Some("dexter-1-0.8b · bfloat16 · 2147 MB VRAM".to_string())
        );
        assert_eq!(parse_healthz_label(r#"{"ok":false}"#), None);

        let msg_bin = mp_encode(&MpVal::Map(vec![
            mp_kv("type", MpVal::Str("actions".to_string())),
            mp_kv(
                "rows",
                MpVal::Array(vec![
                    MpVal::Array(vec![MpVal::F32(0.1), MpVal::F32(0.1), MpVal::F32(0.0), MpVal::F32(0.0), MpVal::F32(0.0)]),
                    MpVal::Array(vec![MpVal::F32(0.7), MpVal::F32(0.8), MpVal::F32(1.0), MpVal::F32(0.0), MpVal::F32(0.0)]),
                ]),
            ),
            mp_kv("pointer_xy", MpVal::Array(vec![MpVal::F32(0.75), MpVal::F32(0.82)])),
            mp_kv("step_status", MpVal::Str("none".to_string())),
            mp_kv("inference_ms", MpVal::F32(460.0)),
        ]));
        match decode_server_msg(&msg_bin).unwrap() {
            DexterServerMsg::Actions { actions, .. } => {
                let last = actions.last().unwrap();
                assert!((last[0] - 0.75).abs() < 1e-4);
                assert!((last[1] - 0.82).abs() < 1e-4);
            }
            other => panic!("unexpected: {:?}", other),
        }

        // Guard embedded runner script invariants (same-volume resolved junction + healthz + pointer_xy)
        assert!(LOCAL_RUNNER_SCRIPT.contains(".resolve()"));
        assert!(LOCAL_RUNNER_SCRIPT.contains("/healthz"));
        assert!(LOCAL_RUNNER_SCRIPT.contains("pointer_xy"));
    }

    #[test]
    fn cleanup_stale_temp_checkpoints_in_only_removes_dexter_checkpoint_dirs() {
        let unique = format!(
            "selabar_test_dexter_cleanup_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let root = std::env::temp_dir().join(unique);
        let ckpt1 = root.join("dexter_checkpoint_111");
        let ckpt2 = root.join("dexter_checkpoint_222");
        let other_dir = root.join("unrelated_temp_dir");
        let matching_file = root.join("dexter_checkpoint_keep.txt");

        std::fs::create_dir_all(ckpt1.join("pretrained_model")).unwrap();
        std::fs::write(ckpt1.join("pretrained_model").join("config.json"), "{}").unwrap();
        std::fs::create_dir_all(&ckpt2).unwrap();
        std::fs::create_dir_all(&other_dir).unwrap();
        std::fs::write(&matching_file, "keep").unwrap();

        let removed = cleanup_stale_temp_checkpoints_in(&root);
        assert_eq!(removed, 2);
        assert!(!ckpt1.exists());
        assert!(!ckpt2.exists());
        assert!(other_dir.is_dir());
        assert!(matching_file.is_file());

        // Second run is a clean no-op
        assert_eq!(cleanup_stale_temp_checkpoints_in(&root), 0);
        // Non-existent dir safely returns 0
        assert_eq!(cleanup_stale_temp_checkpoints_in(&root.join("missing")), 0);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn format_dexter_instruction_wraps_bare_nouns_and_keeps_verbs() {
        assert_eq!(format_dexter_instruction("Gmail"), "Click on Gmail");
        assert_eq!(format_dexter_instruction("OpenAI 2"), "Click on OpenAI 2");
        assert_eq!(format_dexter_instruction("Click on Send"), "Click on Send");
        assert_eq!(format_dexter_instruction("Type a message"), "Type a message");
    }
}

use wasm_bindgen::prelude::*;

const DRAM_BASE: u64 = 0x8000_0000;
const UART_BASE: u64 = 0x1000_0000;
const FB_WIDTH: usize = 320;
const FB_HEIGHT: usize = 200;

#[wasm_bindgen]
pub struct VmConfig {
    pub ram_mb: u32,
    pub vram_mb: u32,
    pub cpu_budget_pct: u32,
}

#[wasm_bindgen]
impl VmConfig {
    #[wasm_bindgen(constructor)]
    pub fn new(ram_mb: u32, vram_mb: u32, cpu_budget_pct: u32) -> Self {
        Self {
            ram_mb: ram_mb.clamp(16, 512),
            vram_mb: vram_mb.clamp(16, 256),
            cpu_budget_pct: cpu_budget_pct.clamp(10, 95),
        }
    }
}

#[wasm_bindgen]
pub struct Rv64Vm {
    ram_mb: u32,
    vram_mb: u32,
    cpu_budget_pct: u32,
    ram: Vec<u8>,
    regs: [u64; 32],
    pc: u64,
    cycles: u64,
    frame_tick: u32,
    running: bool,
    uart_tx: String,
    uart_rx: Vec<u8>,
    fb: Vec<u8>,
    boot_image_name: String,
    boot_image_size: u64,
}

#[wasm_bindgen]
impl Rv64Vm {
    #[wasm_bindgen(constructor)]
    pub fn new(config: &VmConfig) -> Self {
        let alloc_bytes = (config.ram_mb.min(64) as usize) * 1024 * 1024;
        let mut vm = Self {
            ram_mb: config.ram_mb,
            vram_mb: config.vram_mb,
            cpu_budget_pct: config.cpu_budget_pct,
            ram: vec![0; alloc_bytes],
            regs: [0; 32],
            pc: DRAM_BASE,
            cycles: 0,
            frame_tick: 0,
            running: false,
            uart_tx: String::new(),
            uart_rx: Vec::new(),
            fb: vec![0; FB_WIDTH * FB_HEIGHT * 4],
            boot_image_name: String::new(),
            boot_image_size: 0,
        };
        vm.render_visual_fb();
        vm
    }

    pub fn load_image_meta(&mut self, name: String, size_bytes: f64) {
        self.boot_image_name = name;
        self.boot_image_size = size_bytes as u64;
        self.pc = DRAM_BASE;
        self.cycles = 0;
    }

    pub fn load_image_bytes(&mut self, bytes: &[u8]) -> String {
        let max_len = self.ram.len().min(bytes.len());
        self.ram[..max_len].copy_from_slice(&bytes[..max_len]);
        self.pc = DRAM_BASE;
        format!("[rv64-core] Loaded {} bytes into DRAM at 0x{:08x}", max_len, DRAM_BASE)
    }

    pub fn start(&mut self) -> String {
        self.running = true;
        self.uart_tx.push_str(&format!(
            "[rv64-core] UART0 online | DRAM={}MB (backed={}MB) | PC=0x{:08x}\n",
            self.ram_mb,
            self.ram.len() / (1024 * 1024),
            self.pc
        ));
        self.render_visual_fb();
        format!(
            "[rv64-core] Boot sequence ready | RAM={}MB VRAM={}MB CPU-Budget={}% PC=0x{:08x} Image={}",
            self.ram_mb,
            self.vram_mb,
            self.cpu_budget_pct,
            self.pc,
            if self.boot_image_name.is_empty() { "none" } else { &self.boot_image_name }
        )
    }

    pub fn write_uart_rx(&mut self, data: &str) {
        self.uart_rx.extend_from_slice(data.as_bytes());
    }

    pub fn drain_uart_tx(&mut self) -> String {
        let out = self.uart_tx.clone();
        self.uart_tx.clear();
        out
    }

    pub fn fb_width(&self) -> u32 { FB_WIDTH as u32 }
    pub fn fb_height(&self) -> u32 { FB_HEIGHT as u32 }
    pub fn read_framebuffer(&self) -> Vec<u8> { self.fb.clone() }
    pub fn pc_hex(&self) -> String { format!("0x{:08x}", self.pc) }

    pub fn step_batch(&mut self, budget_cycles: u32) -> u64 {
        if !self.running {
            return self.cycles;
        }
        let steps = budget_cycles.min(20_000);
        for _ in 0..steps {
            if let Some(inst) = self.fetch32(self.pc) {
                if inst == 0 {
                    self.cycles = self.cycles.wrapping_add(1);
                    break;
                }
                self.exec_rv64i(inst);
                self.regs[0] = 0;
                self.cycles = self.cycles.wrapping_add(1);
            } else {
                break;
            }
        }
        self.frame_tick = self.frame_tick.wrapping_add(1);
        self.render_visual_fb();
        self.cycles
    }

    pub fn reset(&mut self) {
        self.regs = [0; 32];
        self.pc = DRAM_BASE;
        self.cycles = 0;
        self.frame_tick = 0;
        self.running = false;
        self.uart_tx.clear();
        self.uart_rx.clear();
        self.render_visual_fb();
    }

    pub fn status_json(&self) -> String {
        format!(
            r#"{{"running":{},"pc":"0x{:08x}","cycles":{},"ram_mb":{},"vram_mb":{},"cpu_budget_pct":{},"image":"{}","image_size":{}}}"#,
            self.running, self.pc, self.cycles, self.ram_mb, self.vram_mb,
            self.cpu_budget_pct, self.boot_image_name.replace('"', "\\\""), self.boot_image_size
        )
    }
}

impl Rv64Vm {
    fn fetch32(&self, addr: u64) -> Option<u32> {
        if addr < DRAM_BASE { return None; }
        let off = (addr - DRAM_BASE) as usize;
        if off + 4 > self.ram.len() { return None; }
        Some(u32::from_le_bytes([self.ram[off], self.ram[off + 1], self.ram[off + 2], self.ram[off + 3]]))
    }

    fn load_u64(&self, addr: u64, size: usize) -> u64 {
        if addr == UART_BASE || addr < DRAM_BASE { return 0; }
        let off = (addr - DRAM_BASE) as usize;
        if off + size > self.ram.len() { return 0; }
        let mut val = 0u64;
        for i in 0..size { val |= (self.ram[off + i] as u64) << (i * 8); }
        val
    }

    fn store_u64(&mut self, addr: u64, val: u64, size: usize) {
        if addr == UART_BASE {
            self.uart_tx.push((val & 0xff) as u8 as char);
            return;
        }
        if addr < DRAM_BASE { return; }
        let off = (addr - DRAM_BASE) as usize;
        if off + size > self.ram.len() { return; }
        for i in 0..size { self.ram[off + i] = ((val >> (i * 8)) & 0xff) as u8; }
    }

    fn exec_rv64i(&mut self, inst: u32) {
        let opcode = inst & 0x7f;
        let rd = ((inst >> 7) & 0x1f) as usize;
        let funct3 = (inst >> 12) & 0x7;
        let rs1 = ((inst >> 15) & 0x1f) as usize;
        let rs2 = ((inst >> 20) & 0x1f) as usize;
        let funct7 = (inst >> 25) & 0x7f;
        let imm_i = ((inst as i32) >> 20) as i64 as u64;
        let imm_s = ((((inst >> 25) as i32) << 25) >> 20) as i64 as u64 | (((inst >> 7) & 0x1f) as u64);
        let imm_u = (inst & 0xffff_f000) as i32 as i64 as u64;
        let imm_b = {
            let raw = (((inst >> 31) & 1) << 12) | (((inst >> 7) & 1) << 11)
                | (((inst >> 25) & 0x3f) << 5) | (((inst >> 8) & 0xf) << 1);
            ((raw as i32) << 19 >> 19) as i64 as u64
        };
        let imm_j = {
            let raw = (((inst >> 31) & 1) << 20) | (((inst >> 12) & 0xff) << 12)
                | (((inst >> 20) & 1) << 11) | (((inst >> 21) & 0x3ff) << 1);
            ((raw as i32) << 11 >> 11) as i64 as u64
        };
        let next_pc = self.pc.wrapping_add(4);
        match opcode {
            0x37 => { self.regs[rd] = imm_u; self.pc = next_pc; }
            0x17 => { self.regs[rd] = self.pc.wrapping_add(imm_u); self.pc = next_pc; }
            0x6f => { self.regs[rd] = next_pc; self.pc = self.pc.wrapping_add(imm_j); }
            0x67 => { let t = self.regs[rs1].wrapping_add(imm_i) & !1; self.regs[rd] = next_pc; self.pc = t; }
            0x63 => {
                let (a, b) = (self.regs[rs1], self.regs[rs2]);
                let take = match funct3 {
                    0 => a == b, 1 => a != b, 4 => (a as i64) < (b as i64),
                    5 => (a as i64) >= (b as i64), 6 => a < b, 7 => a >= b, _ => false,
                };
                self.pc = if take { self.pc.wrapping_add(imm_b) } else { next_pc };
            }
            0x03 => {
                let addr = self.regs[rs1].wrapping_add(imm_i);
                self.regs[rd] = match funct3 {
                    0 => (self.load_u64(addr, 1) as i8) as i64 as u64,
                    1 => (self.load_u64(addr, 2) as i16) as i64 as u64,
                    2 => (self.load_u64(addr, 4) as i32) as i64 as u64,
                    3 => self.load_u64(addr, 8),
                    4 => self.load_u64(addr, 1),
                    5 => self.load_u64(addr, 2),
                    6 => self.load_u64(addr, 4),
                    _ => 0,
                };
                self.pc = next_pc;
            }
            0x23 => {
                let addr = self.regs[rs1].wrapping_add(imm_s);
                let val = self.regs[rs2];
                match funct3 {
                    0 => self.store_u64(addr, val, 1), 1 => self.store_u64(addr, val, 2),
                    2 => self.store_u64(addr, val, 4), 3 => self.store_u64(addr, val, 8), _ => {}
                }
                self.pc = next_pc;
            }
            0x13 => {
                let (a, sh) = (self.regs[rs1], (inst >> 20) & 0x3f);
                self.regs[rd] = match funct3 {
                    0 => a.wrapping_add(imm_i), 2 => ((a as i64) < (imm_i as i64)) as u64,
                    3 => (a < imm_i) as u64, 4 => a ^ imm_i, 6 => a | imm_i, 7 => a & imm_i,
                    1 => a << sh,
                    5 => if (funct7 & 0x20) != 0 { ((a as i64) >> sh) as u64 } else { a >> sh },
                    _ => 0,
                };
                self.pc = next_pc;
            }
            0x33 => {
                let (a, b) = (self.regs[rs1], self.regs[rs2]);
                self.regs[rd] = match (funct3, funct7) {
                    (0, 0x00) => a.wrapping_add(b), (0, 0x20) => a.wrapping_sub(b),
                    (1, _) => a << (b & 0x3f), (2, _) => ((a as i64) < (b as i64)) as u64,
                    (3, _) => (a < b) as u64, (4, _) => a ^ b,
                    (5, 0x00) => a >> (b & 0x3f), (5, 0x20) => ((a as i64) >> (b & 0x3f)) as u64,
                    (6, _) => a | b, (7, _) => a & b, _ => 0,
                };
                self.pc = next_pc;
            }
            _ => { self.pc = next_pc; }
        }
    }

    fn render_visual_fb(&mut self) {
        let t = self.frame_tick as f32 * 0.08;
        let pulse = if self.running { 1.0 } else { 0.25 };

        for y in 0..FB_HEIGHT {
            // Smooth deep-slate to teal horizon gradient
            let fy = y as f32 / FB_HEIGHT as f32;
            let scan = if y % 2 == 0 { 1.0 } else { 0.88 };
            for x in 0..FB_WIDTH {
                let i = (y * FB_WIDTH + x) * 4;
                let fx = x as f32 / FB_WIDTH as f32;

                let mut r = (10.0 + fy * 16.0) * scan;
                let mut g = (16.0 + fy * 34.0 + fx * 10.0) * scan;
                let mut b = (28.0 + fy * 52.0) * scan;

                // Subtle live waveform across middle band
                if self.running {
                    let wave = (fx * 18.0 + t).sin() * 14.0 + (fx * 7.0 - t * 0.6).cos() * 7.0;
                    let dy = (y as f32 - (108.0 + wave)).abs();
                    if dy < 2.2 {
                        let glow = (1.0 - dy / 2.2) * pulse;
                        r += 30.0 * glow;
                        g += 200.0 * glow;
                        b += 245.0 * glow;
                    }
                }

                // Bottom-edge register activity strip (32 regs)
                if y >= 186 && y <= 194 {
                    let reg_idx = (x * 32) / FB_WIDTH;
                    let local_x = (x * 32) % FB_WIDTH;
                    if local_x < FB_WIDTH - 2 {
                        let active = (self.regs[reg_idx] != 0) || (self.running && (reg_idx == (self.frame_tick as usize % 32)));
                        if active {
                            r = 52.0; g = 211.0; b = 153.0;
                        } else {
                            r = 22.0; g = 34.0; b = 52.0;
                        }
                    }
                }

                self.fb[i] = r.clamp(0.0, 255.0) as u8;
                self.fb[i + 1] = g.clamp(0.0, 255.0) as u8;
                self.fb[i + 2] = b.clamp(0.0, 255.0) as u8;
                self.fb[i + 3] = 255;
            }
        }
    }
}

#[wasm_bindgen]
pub fn inspect_iso_header(bytes: &[u8]) -> String {
    if bytes.len() >= 0x8006 && &bytes[0x8001..0x8006] == b"CD001" {
        let vol_id = if bytes.len() >= 0x8048 {
            String::from_utf8_lossy(&bytes[0x8028..0x8048]).trim().to_string()
        } else {
            "UNKNOWN".to_string()
        };
        format!(r#"{{"is_iso9660":true,"volume_id":"{}"}}"#, vol_id.replace('"', "\\\""))
    } else if bytes.len() >= 4 && &bytes[0..4] == b"\x7fELF" {
        r#"{"is_iso9660":false,"format":"ELF"}"#.to_string()
    } else if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        r#"{"is_iso9660":false,"format":"GZIP/TAR.GZ"}"#.to_string()
    } else {
        r#"{"is_iso9660":false,"format":"RAW/IMG"}"#.to_string()
    }
}

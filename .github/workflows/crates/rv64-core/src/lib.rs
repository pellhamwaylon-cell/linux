use wasm_bindgen::prelude::*;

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
            ram_mb: ram_mb.clamp(64, 1024),
            vram_mb: vram_mb.clamp(16, 512),
            cpu_budget_pct: cpu_budget_pct.clamp(10, 95),
        }
    }
}

#[wasm_bindgen]
pub struct Rv64Vm {
    ram_mb: u32,
    vram_mb: u32,
    cpu_budget_pct: u32,
    pc: u64,
    cycles: u64,
    running: bool,
    boot_image_name: String,
    boot_image_size: u64,
}

#[wasm_bindgen]
impl Rv64Vm {
    #[wasm_bindgen(constructor)]
    pub fn new(config: &VmConfig) -> Self {
        Self {
            ram_mb: config.ram_mb,
            vram_mb: config.vram_mb,
            cpu_budget_pct: config.cpu_budget_pct,
            pc: 0x8000_0000, // Standard RISC-V DRAM reset vector
            cycles: 0,
            running: false,
            boot_image_name: String::new(),
            boot_image_size: 0,
        }
    }

    pub fn load_image_meta(&mut self, name: String, size_bytes: f64) {
        self.boot_image_name = name;
        self.boot_image_size = size_bytes as u64;
        self.pc = 0x8000_0000;
        self.cycles = 0;
    }

    pub fn start(&mut self) -> String {
        self.running = true;
        format!(
            "[rv64-core] Boot sequence ready | RAM={}MB VRAM={}MB CPU-Budget={}% PC=0x{:08x} Image={}",
            self.ram_mb,
            self.vram_mb,
            self.cpu_budget_pct,
            self.pc,
            if self.boot_image_name.is_empty() {
                "none"
            } else {
                &self.boot_image_name
            }
        )
    }

    pub fn step_batch(&mut self, budget_cycles: u32) -> u64 {
        if !self.running {
            return self.cycles;
        }
        // Milestone 1 stub loop — replace with RV64IMAFDC decoder + TLB cache
        self.cycles = self.cycles.wrapping_add(budget_cycles as u64);
        self.cycles
    }

    pub fn reset(&mut self) {
        self.pc = 0x8000_0000;
        self.cycles = 0;
        self.running = false;
    }

    pub fn status_json(&self) -> String {
        format!(
            r#"{{"running":{},"pc":"0x{:08x}","cycles":{},"ram_mb":{},"vram_mb":{},"cpu_budget_pct":{},"image":"{}","image_size":{}}}"#,
            self.running,
            self.pc,
            self.cycles,
            self.ram_mb,
            self.vram_mb,
            self.cpu_budget_pct,
            self.boot_image_name.replace('"', "\\\""),
            self.boot_image_size
        )
    }
}

/// Checks if the first 32KB+ sector slice contains the ISO9660 "CD001" signature at offset 0x8001.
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
    } else {
        r#"{"is_iso9660":false,"format":"RAW/IMG"}"#.to_string()
    }
}

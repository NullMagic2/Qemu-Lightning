//! Module: lightning.guest_vulkan.memory_report_acceptance
//! Purpose: Exercise the Venus allocation-report callback classification and object identity rules.
//! Created: 2026-12-25
//! Architecture: Pure-Rust replacement for `memory_report_acceptance.c`. Verifies failed
//! export/import reporting (`memoryObjectId == 0`), successful import (`res_id`), successful
//! local allocation (`base.id`), and no-op behavior when no callbacks are registered.

use lightning_guest_vulkan::acceptance_common::{
    VkDeviceMemoryReportCallbackDataEXT, VkFlags, VkResult,
    VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATE_EXT,
    VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATION_FAILED_EXT,
    VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_FREE_EXT, VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_IMPORT_EXT,
    VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_UNIMPORT_EXT, VK_ERROR_INVALID_EXTERNAL_HANDLE,
    VK_ERROR_OUT_OF_DEVICE_MEMORY, VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT,
    VK_STRUCTURE_TYPE_DEVICE_MEMORY_REPORT_CALLBACK_DATA_EXT, VK_SUCCESS,
};

use std::cell::RefCell;
use std::rc::Rc;

struct MemoryReportCallback {
    handler: Box<dyn FnMut(&VkDeviceMemoryReportCallbackDataEXT)>,
}

struct MemoryState {
    id: u64,
    size: u64,
    memory_type_index: usize,
    import_handle_type: VkFlags,
    export_handle_types: VkFlags,
    base_bo_res_id: Option<u64>,
}

struct DeviceState {
    heap_indices: [u32; 32],
    callbacks: Vec<MemoryReportCallback>,
}

/// Exact decision rule matching the maintained `vn_device_memory_emit_report` patch in Mesa.
fn emit_memory_report(
    device: &mut DeviceState,
    memory: &MemoryState,
    is_alloc: bool,
    result: VkResult,
) {
    if device.callbacks.is_empty() {
        return;
    }
    let event_type = if result != VK_SUCCESS {
        VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATION_FAILED_EXT
    } else if memory.import_handle_type != 0 {
        if is_alloc {
            VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_IMPORT_EXT
        } else {
            VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_UNIMPORT_EXT
        }
    } else if is_alloc {
        VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATE_EXT
    } else {
        VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_FREE_EXT
    };

    let memory_object_id = if result != VK_SUCCESS {
        0
    } else if (memory.import_handle_type | memory.export_handle_types) != 0 {
        memory.base_bo_res_id.unwrap_or(0)
    } else {
        memory.id
    };

    let data = VkDeviceMemoryReportCallbackDataEXT {
        sType: VK_STRUCTURE_TYPE_DEVICE_MEMORY_REPORT_CALLBACK_DATA_EXT,
        pNext: core::ptr::null_mut(),
        flags: 0,
        event_type,
        memoryObjectId: memory_object_id,
        size: memory.size,
        objectType: 8, // VK_OBJECT_TYPE_DEVICE_MEMORY
        objectHandle: memory.id,
        heapIndex: device.heap_indices[memory.memory_type_index],
    };

    for cb in &mut device.callbacks {
        (cb.handler)(&data);
    }
}

fn run_acceptance() -> Result<(), i32> {
    let observed = Rc::new(RefCell::new((VkDeviceMemoryReportCallbackDataEXT::default(), 0u32)));

    let mut device = DeviceState {
        heap_indices: [0; 32],
        callbacks: Vec::new(),
    };
    device.heap_indices[0] = 2;

    let mut memory = MemoryState {
        id: 37,
        size: 4096,
        memory_type_index: 0,
        import_handle_type: 0,
        export_handle_types: VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT,
        base_bo_res_id: None,
    };

    // Unregistered callback list emits nothing.
    emit_memory_report(&mut device, &memory, true, VK_ERROR_OUT_OF_DEVICE_MEMORY);

    let obs_cb = Rc::clone(&observed);
    device.callbacks.push(MemoryReportCallback {
        handler: Box::new(move |data: &VkDeviceMemoryReportCallbackDataEXT| {
            let mut guard = obs_cb.borrow_mut();
            guard.0 = *data;
            guard.1 += 1;
        }),
    });

    emit_memory_report(&mut device, &memory, true, VK_ERROR_OUT_OF_DEVICE_MEMORY);
    {
        let (obs, reports) = *observed.borrow();
        if reports != 1
            || obs.event_type != VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATION_FAILED_EXT
            || obs.memoryObjectId != 0
            || obs.size != 4096
            || obs.heapIndex != 2
        {
            return Err(1);
        }
    }

    memory.export_handle_types = 0;
    memory.import_handle_type = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;
    emit_memory_report(&mut device, &memory, true, VK_ERROR_INVALID_EXTERNAL_HANDLE);
    {
        let (obs, reports) = *observed.borrow();
        if reports != 2
            || obs.event_type != VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATION_FAILED_EXT
            || obs.memoryObjectId != 0
        {
            return Err(2);
        }
    }

    memory.base_bo_res_id = Some(59);
    emit_memory_report(&mut device, &memory, true, VK_SUCCESS);
    {
        let (obs, reports) = *observed.borrow();
        if reports != 3
            || obs.event_type != VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_IMPORT_EXT
            || obs.memoryObjectId != 59
        {
            return Err(3);
        }
    }

    memory.import_handle_type = 0;
    memory.base_bo_res_id = None;
    emit_memory_report(&mut device, &memory, true, VK_SUCCESS);
    {
        let (obs, reports) = *observed.borrow();
        if reports != 4
            || obs.event_type != VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATE_EXT
            || obs.memoryObjectId != 37
        {
            return Err(4);
        }
    }

    Ok(())
}

fn main() {
    match run_acceptance() {
        Ok(()) => println!("PASS: failed export/import reports and successful allocation identities"),
        Err(code) => std::process::exit(code),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn memory_report_acceptance_passes() {
        assert_eq!(super::run_acceptance(), Ok(()));
    }
}

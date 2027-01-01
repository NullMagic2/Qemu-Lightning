/* Module: lightning.direct3d_umd.constant_upload
 * Purpose: Stream frequent D3D11 constant changes through Gallium's existing
 * user_buffer uploader, coalescing updates until draw or compute dispatch.
 * Include after State.h in the resource, shader, draw and compute DDIs.
 */
#pragma once

#include "util/bitscan.h"

/* Only a whole update/discard establishes an authoritative CPU copy. Active
 * stages snapshot dirty slots right before draw/dispatch, avoiding uploads for
 * overwritten updates or inactive shader stages. */
static inline void
BindConstantRange(Device *device, mesa_shader_stage stage, unsigned slot,
                  Resource *resource, unsigned offset, unsigned size)
{
   struct pipe_constant_buffer cb = {};
   if (resource && size) {
      cb.buffer_size = size;
      if (resource->constants_current) {
         cb.user_buffer = resource->constant_data + offset;
      } else {
         cb.buffer = resource->resource;
         cb.buffer_offset = offset;
      }
      device->bound_cb_sizes[stage][slot] = size;
   } else {
      device->bound_cb_sizes[stage][slot] = 0;
   }
   device->pipe->set_constant_buffer(device->pipe, stage, slot, &cb);
}

static inline void
SetConstantRange(Device *device, mesa_shader_stage stage, unsigned slot,
                 Resource *resource, unsigned offset, unsigned size)
{
   if (!size)
      resource = NULL;
   ConstantBinding &binding = device->constant_bindings[stage][slot];
   if (binding.resource == resource && binding.offset == offset && binding.size == size)
      return;
   if (binding.resource)
      binding.resource->constant_slots[stage] &= ~(1u << slot);
   if (resource) {
      binding = {resource, offset, size};
      resource->constant_slots[stage] |= 1u << slot;
   } else {
      binding = {};
   }
   device->dirty_constants[stage] |= 1u << slot;
}

/* Mark bound slots dirty on update, or unbind them immediately on destroy. */
static inline void
RefreshConstantRanges(Device *device, Resource *resource, bool destroy = false)
{
   for (unsigned stage = 0; stage < MESA_SHADER_STAGES; ++stage) {
      unsigned slots = resource->constant_slots[stage];
      if (!destroy) {
         if (slots)
            device->dirty_constants[stage] |= (uint16_t)slots;
         continue;
      }
      resource->constant_slots[stage] = 0;
      while (slots) {
         unsigned slot = u_bit_scan(&slots);
         device->constant_bindings[stage][slot] = {};
         device->dirty_constants[stage] |= 1u << slot;
      }
      /* Flush any dirty UBO slots on destroy so a buffer previously replaced by
       * SetConstantRange is also unbound inside Zink before resource_release. */
      unsigned dirty = device->dirty_constants[stage];
      if (!dirty)
         continue;
      device->dirty_constants[stage] = 0;
      while (dirty) {
         unsigned slot = u_bit_scan(&dirty);
         const ConstantBinding &binding = device->constant_bindings[stage][slot];
         BindConstantRange(device, (mesa_shader_stage)stage, slot,
                           binding.resource, binding.offset, binding.size);
      }
   }
}

static inline void
FlushStageConstants(Device *device, mesa_shader_stage stage)
{
   const Shader *shader = device->bound_shaders[stage];
   if (!shader || !shader->nir)
      return;
   unsigned dirty = device->dirty_constants[stage] & shader->bindings.cb_used_mask;
   if (!dirty)
      return;
   device->dirty_constants[stage] &= ~(uint16_t)dirty;
   while (dirty) {
      unsigned slot = u_bit_scan(&dirty);
      const ConstantBinding &binding = device->constant_bindings[stage][slot];
      unsigned limit = slot < SHADER_NIR_PUBLIC_CONSTANT_SLOTS ? shader->bindings.cb_bytes[slot] : binding.size;
      unsigned bind_size = limit ? MIN2(binding.size, limit) : binding.size;
      BindConstantRange(device, stage, slot,
                        binding.resource, binding.offset, bind_size);
   }
}

static inline void
FlushGraphicsConstants(Device *device)
{
   FlushStageConstants(device, MESA_SHADER_VERTEX);
   FlushStageConstants(device, MESA_SHADER_FRAGMENT);
   if (device->bound_shaders[MESA_SHADER_GEOMETRY])
      FlushStageConstants(device, MESA_SHADER_GEOMETRY);
   if (device->bound_shaders[MESA_SHADER_TESS_CTRL])
      FlushStageConstants(device, MESA_SHADER_TESS_CTRL);
   if (device->bound_shaders[MESA_SHADER_TESS_EVAL])
      FlushStageConstants(device, MESA_SHADER_TESS_EVAL);
}

/* Buffer copies, partial updates and other non-streaming accesses need the
 * normal GPU resource. Resume direct binding until the next full update. */
static inline void
MaterializeConstants(Device *device, Resource *resource)
{
   if (!resource->constants_current)
      return;
   struct pipe_resource *buffer = resource->resource;
   device->pipe->buffer_subdata(device->pipe, buffer,
      PIPE_MAP_WRITE | PIPE_MAP_PERSISTENT | PIPE_MAP_DISCARD_WHOLE_RESOURCE,
      0, buffer->width0, resource->constant_data);
   resource->constants_current = false;
   RefreshConstantRanges(device, resource);
}

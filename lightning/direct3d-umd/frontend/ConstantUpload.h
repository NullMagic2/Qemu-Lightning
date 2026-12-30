/* Module: lightning.direct3d_umd.constant_upload
 * Purpose: Stream frequent D3D11 constant changes through Gallium's existing
 * user_buffer uploader. Include after State.h in the resource and shader DDIs.
 */
#pragma once

/* Only a whole discard establishes an authoritative CPU copy. A bound slot
 * takes an immediate snapshot, just like the interface constants in D3D11.cpp.
 * No writes touch the storage of a draw already queued by Zink. */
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
   }
   device->pipe->set_constant_buffer(device->pipe, stage, slot, &cb);
}

static inline void
SetConstantRange(Device *device, mesa_shader_stage stage, unsigned slot,
                 Resource *resource, unsigned offset, unsigned size)
{
   ConstantBinding &binding = device->constant_bindings[stage][slot];
   if (resource && binding.resource == resource &&
       binding.offset == offset && binding.size == size)
      return;
   if (binding.resource)
      binding.resource->constant_slots[stage] &= ~(1u << slot);
   binding = {};
   if (resource && resource->constant_data && size) {
      binding = {resource, offset, size};
      resource->constant_slots[stage] |= 1u << slot;
   }
   BindConstantRange(device, stage, slot, resource, offset, size);
}

/* Visit just the slots that point to this resource. No texture or private
 * driver slots participate, and changing one stage preserves the others. */
static inline void
RefreshConstantRanges(Device *device, Resource *resource, bool destroy = false)
{
   for (unsigned stage = 0; stage < MESA_SHADER_STAGES; ++stage) {
      unsigned slots = resource->constant_slots[stage];
      for (unsigned slot = 0; slots; ++slot, slots >>= 1) {
         if (!(slots & 1))
            continue;
         ConstantBinding &binding = device->constant_bindings[stage][slot];
         if (destroy)
            binding = {};
         else
            BindConstantRange(device, (mesa_shader_stage)stage, slot,
                              resource, binding.offset, binding.size);
      }
   }
}

/* Buffer copies, partial updates and other non-streaming accesses need the
 * normal GPU resource. Resume direct binding until the next full discard. */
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

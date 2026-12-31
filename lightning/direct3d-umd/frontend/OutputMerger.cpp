/**************************************************************************
 *
 * Copyright 2012-2021 VMware, Inc.
 * All Rights Reserved.
 *
 * Permission is hereby granted, free of charge, to any person obtaining a
 * copy of this software and associated documentation files (the
 * "Software"), to deal in the Software without restriction, including
 * without limitation the rights to use, copy, modify, merge, publish,
 * distribute, sub license, and/or sell copies of the Software, and to
 * permit persons to whom the Software is furnished to do so, subject to
 * the following conditions:
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NON-INFRINGEMENT. IN NO EVENT SHALL
 * THE COPYRIGHT HOLDERS, AUTHORS AND/OR ITS SUPPLIERS BE LIABLE FOR ANY CLAIM,
 * DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
 * OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE
 * USE OR OTHER DEALINGS IN THE SOFTWARE.
 *
 * The above copyright notice and this permission notice (including the
 * next paragraph) shall be included in all copies or substantial portions
 * of the Software.
 *
 **************************************************************************/

/*
 * OutputMerger.cpp --
 *    Functions that manipulate the output merger state.
 */


#include "OutputMerger.h"
#include "State.h"

#include "Debug.h"
#include "Format.h"
#include "BufferRenderTarget.h"

#include "util/u_framebuffer.h"
#include "util/format/u_format.h"


/* D3D buffer render targets have Texture1D rasterization semantics. Gallium
 * surfaces require images, so the existing native DDI adapter supplies a view
 * image and ordered bit-preserving copies through the target's Gallium API. */
static const unsigned BUFFER_RTV_MAX_ELEMENTS = 16384;

static void
SyncBufferRenderTarget(struct pipe_context *pipe, RenderTargetView *view, bool publish)
{
   if (!view || !view->buffer)
      return;

   lightning_buffer_render_target_copy(pipe, view->buffer, view->surface.texture,
                                        view->buffer_offset, publish);
}

void
PrepareBufferRenderTargets(Device *device)
{
   for (unsigned slot = 0; slot < PIPE_MAX_COLOR_BUFS; ++slot)
      SyncBufferRenderTarget(device->pipe, device->buffer_render_targets[slot], false);
}

void
PublishBufferRenderTargets(Device *device)
{
   for (unsigned slot = 0; slot < PIPE_MAX_COLOR_BUFS; ++slot)
      SyncBufferRenderTarget(device->pipe, device->buffer_render_targets[slot], true);
}


/*
 * ----------------------------------------------------------------------
 *
 * CalcPrivateRenderTargetViewSize --
 *
 *    The CalcPrivateRenderTargetViewSize function determines the size
 *    of the user-mode display driver's private region of memory
 *    (that is, the size of internal driver structures, not the size
 *    of the resource video memory) for a render target view.
 *
 * ----------------------------------------------------------------------
 */


SIZE_T APIENTRY
CalcPrivateRenderTargetViewSize(
   D3D10DDI_HDEVICE hDevice,                                               // IN
   __in const D3D10DDIARG_CREATERENDERTARGETVIEW *pCreateRenderTargetView) // IN
{
   return sizeof(RenderTargetView);
}


/*
 * ----------------------------------------------------------------------
 *
 * CreateRenderTargetView --
 *
 *    The CreateRenderTargetView function creates a render target view.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
CreateRenderTargetView(
   D3D10DDI_HDEVICE hDevice,                                               // IN
   __in const D3D10DDIARG_CREATERENDERTARGETVIEW *pCreateRenderTargetView, // IN
   D3D10DDI_HRENDERTARGETVIEW hRenderTargetView,                           // IN
   D3D10DDI_HRTRENDERTARGETVIEW hRTRenderTargetView)                       // IN
{
   LOG_ENTRYPOINT();

   struct pipe_resource *resource = CastPipeResource(pCreateRenderTargetView->hDrvResource);
   RenderTargetView *pRTView = CastRenderTargetView(hRenderTargetView);

   struct pipe_surface desc;

   memset(pRTView, 0, sizeof *pRTView);
   memset(&desc, 0, sizeof desc);
   desc.format = FormatTranslate(pCreateRenderTargetView->Format, false);
   if (!resource || desc.format == PIPE_FORMAT_NONE) {
      SetError(hDevice, E_INVALIDARG);
      return;
   }

   switch (pCreateRenderTargetView->ResourceDimension) {
   case D3D10DDIRESOURCE_BUFFER:
   {
      struct pipe_context *pipe = CastPipeContext(hDevice);
      const unsigned first = pCreateRenderTargetView->Buffer.ElementOffset;
      const unsigned count = pCreateRenderTargetView->Buffer.ElementWidth;
      const unsigned element_bytes = util_format_get_blocksize(desc.format);
      const uint64_t offset = (uint64_t)first * element_bytes;
      const uint64_t bytes = (uint64_t)count * element_bytes;

      if (resource->target != PIPE_BUFFER || resource->nr_samples > 1 ||
          !(resource->bind & PIPE_BIND_RENDER_TARGET) ||
          !count || count > BUFFER_RTV_MAX_ELEMENTS || !element_bytes ||
          util_format_get_blockwidth(desc.format) != 1 ||
          util_format_get_blockheight(desc.format) != 1 ||
          util_format_is_depth_or_stencil(desc.format) ||
          offset > resource->width0 || bytes > resource->width0 - offset) {
         SetError(hDevice, E_INVALIDARG);
         return;
      }
      if (!lightning_buffer_render_target_supported(pipe) ||
          !pipe->screen->is_format_supported(pipe->screen, desc.format, PIPE_TEXTURE_1D,
                                             0, 0, PIPE_BIND_RENDER_TARGET)) {
         SetError(hDevice, DXGI_DDI_ERR_UNSUPPORTED);
         return;
      }

      struct pipe_resource image = {};
      image.target = PIPE_TEXTURE_1D;
      image.format = desc.format;
      image.width0 = count;
      image.height0 = image.depth0 = image.array_size = 1;
      image.bind = PIPE_BIND_RENDER_TARGET;
      image.usage = PIPE_USAGE_DEFAULT;
      desc.texture = pipe->screen->resource_create(pipe->screen, &image);
      if (!desc.texture) {
         SetError(hDevice, E_OUTOFMEMORY);
         return;
      }
      pipe_resource_reference(&pRTView->buffer, resource);
      pRTView->buffer_offset = (unsigned)offset;
      break;
   }
   case D3D10DDIRESOURCE_TEXTURE1D:
      ASSERT(pCreateRenderTargetView->Tex1D.ArraySize != (UINT)-1);
      desc.level = pCreateRenderTargetView->Tex1D.MipSlice;
      desc.first_layer = pCreateRenderTargetView->Tex1D.FirstArraySlice;
      desc.last_layer = pCreateRenderTargetView->Tex1D.ArraySize - 1 +
                                 desc.first_layer;
      break;
   case D3D10DDIRESOURCE_TEXTURE2D:
      ASSERT(pCreateRenderTargetView->Tex2D.ArraySize != (UINT)-1);
      desc.level = pCreateRenderTargetView->Tex2D.MipSlice;
      desc.first_layer = pCreateRenderTargetView->Tex2D.FirstArraySlice;
      desc.last_layer = pCreateRenderTargetView->Tex2D.ArraySize - 1 +
                                 desc.first_layer;
      break;
   case D3D10DDIRESOURCE_TEXTURE3D:
      desc.level = pCreateRenderTargetView->Tex3D.MipSlice;
      desc.first_layer = pCreateRenderTargetView->Tex3D.FirstW;
      desc.last_layer = pCreateRenderTargetView->Tex3D.WSize - 1 +
                                 desc.first_layer;
      break;
   case D3D10DDIRESOURCE_TEXTURECUBE:
      ASSERT(pCreateRenderTargetView->TexCube.ArraySize != (UINT)-1);
      desc.level = pCreateRenderTargetView->TexCube.MipSlice;
      desc.first_layer = pCreateRenderTargetView->TexCube.FirstArraySlice;
      desc.last_layer = pCreateRenderTargetView->TexCube.ArraySize - 1 +
                                 desc.first_layer;
      break;
   default:
      ASSERT(0);
      return;
   }

   if (!desc.texture)
      pipe_resource_reference(&desc.texture, resource);
   pRTView->surface = desc;
   pRTView->is_a8_unorm = pCreateRenderTargetView->Format == DXGI_FORMAT_A8_UNORM;
   pRTView->hRTRenderTargetView = hRTRenderTargetView;
   pRTView->owner = CastResource(pCreateRenderTargetView->hDrvResource);
   pRTView->next = pRTView->owner->render_views;
   pRTView->owner->render_views = pRTView;
}


/*
 * ----------------------------------------------------------------------
 *
 * DestroyRenderTargetView --
 *
 *    The DestroyRenderTargetView function destroys the specified
 *    render target view object. The render target view object can
 *    be destoyed only if it is not currently bound to a display device.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
DestroyRenderTargetView(D3D10DDI_HDEVICE hDevice,                       // IN
                        D3D10DDI_HRENDERTARGETVIEW hRenderTargetView)   // IN
{
   LOG_ENTRYPOINT();

   RenderTargetView *pRTView = CastRenderTargetView(hRenderTargetView);

   /* Failed creation leaves a zeroed, safely destructible wrapper. */
   if (!pRTView->owner)
      return;

   for (RenderTargetView **link = &pRTView->owner->render_views; *link; link = &(*link)->next) {
      if (*link == pRTView) {
         *link = pRTView->next;
         break;
      }
   }
   struct pipe_context *pipe = CastPipeContext(hDevice);
   ReleasePipeResource(pipe, &pRTView->surface.texture);
   ReleasePipeResource(pipe, &pRTView->buffer);
   pRTView->owner = NULL;
}


/*
 * Qemu Lightning: the D3D float clear color in the target format's
 * representation (shared by ClearRenderTargetView and D3D11.1 ClearView).
 */
static void
RenderTargetClearColor(enum pipe_format format, const FLOAT pColorRGBA[4],
                       union pipe_color_union *clear_color)
{

   /*
    * DX10 always uses float clear color but gallium does not.
    * Conversion should just be ordinary conversion. Actual clamping will
    * be done later but need to make sure values exceeding int/uint range
    * are handled correctly.
    */
   if (util_format_is_pure_integer(format)) {
      if (util_format_is_pure_sint(format)) {
         unsigned i;
         /* If only MIN_INT/UINT32 in c++ code would work... */
         int min_int32 = 0x80000000;
         int max_int32 = 0x7fffffff;
         for (i = 0; i < 4; i++) {
            float value = pColorRGBA[i];
            /* This is an expanded clamp to handle NaN and integer conversion. */
            if (util_is_nan(value)) {
               clear_color->i[i] = 0;
            } else if (value <= (float)min_int32) {
               clear_color->i[i] = min_int32;
            } else if (value >= (float)max_int32) {
               clear_color->i[i] = max_int32;
            } else {
               clear_color->i[i] = value;
            }
         }
      }
      else {
         assert(util_format_is_pure_uint(format));
         unsigned i;
         unsigned max_uint32 = 0xffffffffU;
         for (i = 0; i < 4; i++) {
            float value = pColorRGBA[i];
            /* This is an expanded clamp to handle NaN and integer conversion. */
            if (!(value >= 0.0f)) {
               /* Handles NaN. */
               clear_color->ui[i] = 0;
            } else if (value >= (float)max_uint32) {
               clear_color->ui[i] = max_uint32;
            } else {
               clear_color->ui[i] = value;
            }
         }
      }
   }
   else {
      clear_color->f[0] = pColorRGBA[0];
      clear_color->f[1] = pColorRGBA[1];
      clear_color->f[2] = pColorRGBA[2];
      clear_color->f[3] = pColorRGBA[3];
   }
}


/*
 * ----------------------------------------------------------------------
 *
 * ClearRenderTargetView --
 *
 *    The ClearRenderTargetView function clears the specified
 *    render target view by setting it to a constant value.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
ClearRenderTargetView(D3D10DDI_HDEVICE hDevice,                      // IN
                      D3D10DDI_HRENDERTARGETVIEW hRenderTargetView,  // IN
                      FLOAT pColorRGBA[4])                           // IN
{
   LOG_ENTRYPOINT();

   struct pipe_context *pipe = CastPipeContext(hDevice);
   struct pipe_surface *surface = CastPipeRenderTargetView(hRenderTargetView);
   union pipe_color_union clear_color;

   RenderTargetView *view = CastRenderTargetView(hRenderTargetView);
   SyncBufferRenderTarget(pipe, view, false);
   const FLOAT a8_rgba[4] = {pColorRGBA[3], 0.0f, 0.0f, 0.0f};
   RenderTargetClearColor(surface->format, view && view->is_a8_unorm ? a8_rgba : pColorRGBA, &clear_color);

   pipe->clear_render_target(pipe,
                             surface,
                             &clear_color,
                             0, 0,
                             pipe_surface_width(surface),
                             pipe_surface_height(surface),
                             true);
   SyncBufferRenderTarget(pipe, view, true);
}


/*
 * Qemu Lightning: D3D11.1 ClearView on a render target view. No rectangles
 * clears the whole view; rectangles are clipped to it.
 */
void
ClearRenderTargetViewRects(D3D10DDI_HDEVICE hDevice, D3D10DDI_HRENDERTARGETVIEW hRenderTargetView,
                           const FLOAT pColorRGBA[4], const D3D10_DDI_RECT *pRects, UINT NumRects)
{
   struct pipe_context *pipe = CastPipeContext(hDevice);
   struct pipe_surface *surface = CastPipeRenderTargetView(hRenderTargetView);
   int width = pipe_surface_width(surface), height = pipe_surface_height(surface);
   union pipe_color_union clear_color;

   RenderTargetView *view = CastRenderTargetView(hRenderTargetView);
   SyncBufferRenderTarget(pipe, view, false);
   const FLOAT a8_rgba[4] = {pColorRGBA[3], 0.0f, 0.0f, 0.0f};
   RenderTargetClearColor(surface->format, view && view->is_a8_unorm ? a8_rgba : pColorRGBA, &clear_color);
   if (!pRects || !NumRects) {
      pipe->clear_render_target(pipe, surface, &clear_color, 0, 0, width, height, true);
      SyncBufferRenderTarget(pipe, view, true);
      return;
   }
   for (UINT i = 0; i < NumRects; i++) {
      int left = MAX2(pRects[i].left, 0), top = MAX2(pRects[i].top, 0);
      int right = MIN2(pRects[i].right, width), bottom = MIN2(pRects[i].bottom, height);
      if (left < right && top < bottom)
         pipe->clear_render_target(pipe, surface, &clear_color, left, top, right - left,
                                   bottom - top, true);
   }
   SyncBufferRenderTarget(pipe, view, true);
}


/*
 * ----------------------------------------------------------------------
 *
 * CalcPrivateDepthStencilViewSize --
 *
 *    The CalcPrivateDepthStencilViewSize function determines the size
 *    of the user-mode display driver's private region of memory
 *    (that is, the size of internal driver structures, not the size
 *    of the resource video memory) for a depth stencil view.
 *
 * ----------------------------------------------------------------------
 */

SIZE_T APIENTRY
CalcPrivateDepthStencilViewSize(
   D3D10DDI_HDEVICE hDevice,                                               // IN
   __in const D3D10DDIARG_CREATEDEPTHSTENCILVIEW *pCreateDepthStencilView) // IN
{
   return sizeof(DepthStencilView);
}


/*
 * ----------------------------------------------------------------------
 *
 * CreateDepthStencilView --
 *
 *    The CreateDepthStencilView function creates a depth stencil view.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
CreateDepthStencilView(
   D3D10DDI_HDEVICE hDevice,                                               // IN
   __in const D3D10DDIARG_CREATEDEPTHSTENCILVIEW *pCreateDepthStencilView, // IN
   D3D10DDI_HDEPTHSTENCILVIEW hDepthStencilView,                           // IN
   D3D10DDI_HRTDEPTHSTENCILVIEW hRTDepthStencilView)                       // IN
{
   LOG_ENTRYPOINT();

   struct pipe_resource *resource = CastPipeResource(pCreateDepthStencilView->hDrvResource);
   DepthStencilView *pDSView = CastDepthStencilView(hDepthStencilView);

   struct pipe_surface desc;

   memset(&desc, 0, sizeof desc);
   pipe_resource_reference(&desc.texture, resource);
   desc.format = FormatTranslate(pCreateDepthStencilView->Format, true);

   switch (pCreateDepthStencilView->ResourceDimension) {
   case D3D10DDIRESOURCE_TEXTURE1D:
      ASSERT(pCreateDepthStencilView->Tex1D.ArraySize != (UINT)-1);
      desc.level = pCreateDepthStencilView->Tex1D.MipSlice;
      desc.first_layer = pCreateDepthStencilView->Tex1D.FirstArraySlice;
      desc.last_layer = pCreateDepthStencilView->Tex1D.ArraySize - 1 +
                                 desc.first_layer;
      break;
   case D3D10DDIRESOURCE_TEXTURE2D:
      ASSERT(pCreateDepthStencilView->Tex2D.ArraySize != (UINT)-1);
      desc.level = pCreateDepthStencilView->Tex2D.MipSlice;
      desc.first_layer = pCreateDepthStencilView->Tex2D.FirstArraySlice;
      desc.last_layer = pCreateDepthStencilView->Tex2D.ArraySize - 1 +
                                 desc.first_layer;
      break;
   case D3D10DDIRESOURCE_TEXTURECUBE:
      ASSERT(pCreateDepthStencilView->TexCube.ArraySize != (UINT)-1);
      desc.level = pCreateDepthStencilView->TexCube.MipSlice;
      desc.first_layer = pCreateDepthStencilView->TexCube.FirstArraySlice;
      desc.last_layer = pCreateDepthStencilView->TexCube.ArraySize - 1 +
                                 desc.first_layer;
      break;
   default:
      ASSERT(0);
      return;
   }

   pDSView->surface = desc;
   pDSView->read_only = 0;
   pDSView->owner = CastResource(pCreateDepthStencilView->hDrvResource);
   pDSView->next = pDSView->owner->depth_views;
   pDSView->owner->depth_views = pDSView;
}


/*
 * ----------------------------------------------------------------------
 *
 * DestroyDepthStencilView --
 *
 *    The DestroyDepthStencilView function destroys the specified
 *    depth stencil view object. The depth stencil view object can
 *    be destoyed only if it is not currently bound to a display device.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
DestroyDepthStencilView(D3D10DDI_HDEVICE hDevice,                       // IN
                        D3D10DDI_HDEPTHSTENCILVIEW hDepthStencilView)   // IN
{
   LOG_ENTRYPOINT();

   DepthStencilView *pDSView = CastDepthStencilView(hDepthStencilView);

   for (DepthStencilView **link = &pDSView->owner->depth_views; *link; link = &(*link)->next) {
      if (*link == pDSView) {
         *link = pDSView->next;
         break;
      }
   }
   ReleasePipeResource(CastPipeContext(hDevice), &pDSView->surface.texture);
}


/*
 * ----------------------------------------------------------------------
 *
 * ClearDepthStencilView --
 *
 *    The ClearDepthStencilView function clears the specified
 *    currently bound depth-stencil view.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
ClearDepthStencilView(D3D10DDI_HDEVICE hDevice,                      // IN
                      D3D10DDI_HDEPTHSTENCILVIEW hDepthStencilView,  // IN
                      UINT Flags,                                    // IN
                      FLOAT Depth,                                   // IN
                      UINT8 Stencil)                                 // IN
{
   LOG_ENTRYPOINT();

   struct pipe_context *pipe = CastPipeContext(hDevice);
   struct pipe_surface *surface = CastPipeDepthStencilView(hDepthStencilView);

   unsigned flags = 0;
   if (Flags & D3D10_DDI_CLEAR_DEPTH) {
      flags |= PIPE_CLEAR_DEPTH;
   }
   if (Flags & D3D10_DDI_CLEAR_STENCIL) {
      flags |= PIPE_CLEAR_STENCIL;
   }

   pipe->clear_depth_stencil(pipe,
                             surface,
                             flags,
                             Depth,
                             Stencil,
                             0, 0,
                             pipe_surface_width(surface),
                             pipe_surface_height(surface),
                             true);
}


/*
 * ----------------------------------------------------------------------
 *
 * CalcPrivateBlendStateSize --
 *
 *    The CalcPrivateBlendStateSize function determines the size of
 *    the user-mode display driver's private region of memory (that
 *    is, the size of internal driver structures, not the size of
 *    the resource video memory) for a blend state.
 *
 * ----------------------------------------------------------------------
 */

SIZE_T APIENTRY
CalcPrivateBlendStateSize(D3D10DDI_HDEVICE hDevice,                     // IN
                          __in const D3D10_DDI_BLEND_DESC *pBlendDesc)  // IN
{
   return sizeof(BlendState);
}


/*
 * ----------------------------------------------------------------------
 *
 * CalcPrivateBlendStateSize1 --
 *
 *    The CalcPrivateBlendStateSize1 function determines the size of
 *    the user-mode display driver's private region of memory (that
 *    is, the size of internal driver structures, not the size of
 *    the resource video memory) for a blend state.
 *
 * ----------------------------------------------------------------------
 */

SIZE_T APIENTRY
CalcPrivateBlendStateSize1(D3D10DDI_HDEVICE hDevice,                     // IN
                           __in const D3D10_1_DDI_BLEND_DESC *pBlendDesc)  // IN
{
   return sizeof(BlendState);
}


/*
 * ----------------------------------------------------------------------
 *
 * translateBlendOp --
 *
 *   Translate blend function from svga3d to gallium representation.
 *
 * ----------------------------------------------------------------------
 */
static uint
translateBlendOp(D3D10_DDI_BLEND_OP op)
{
   switch (op) {
   case D3D10_DDI_BLEND_OP_ADD:
      return PIPE_BLEND_ADD;
   case D3D10_DDI_BLEND_OP_SUBTRACT:
      return PIPE_BLEND_SUBTRACT;
   case D3D10_DDI_BLEND_OP_REV_SUBTRACT:
      return PIPE_BLEND_REVERSE_SUBTRACT;
   case D3D10_DDI_BLEND_OP_MIN:
      return PIPE_BLEND_MIN;
   case D3D10_DDI_BLEND_OP_MAX:
      return PIPE_BLEND_MAX;
   default:
      assert(0);
      return PIPE_BLEND_ADD;
   }
}


/*
 * ----------------------------------------------------------------------
 *
 * translateBlend --
 *
 *   Translate blend factor from svga3d to gallium representation.
 *
 * ----------------------------------------------------------------------
 */
static uint
translateBlend(Device *pDevice,
               D3D10_DDI_BLEND blend)
{
   if (!pDevice->max_dual_source_render_targets) {
      switch (blend) {
      case D3D10_DDI_BLEND_SRC1_COLOR:
      case D3D10_DDI_BLEND_SRC1_ALPHA:
         LOG_UNSUPPORTED(true);
         return D3D10_DDI_BLEND_ZERO;
      case D3D10_DDI_BLEND_INV_SRC1_COLOR:
      case D3D10_DDI_BLEND_INV_SRC1_ALPHA:
         LOG_UNSUPPORTED(true);
         return D3D10_DDI_BLEND_ONE;
      default:
         break;
      }
   }

   switch (blend) {
   case D3D10_DDI_BLEND_ZERO:
      return PIPE_BLENDFACTOR_ZERO;
   case D3D10_DDI_BLEND_ONE:
      return PIPE_BLENDFACTOR_ONE;
   case D3D10_DDI_BLEND_SRC_COLOR:
      return PIPE_BLENDFACTOR_SRC_COLOR;
   case D3D10_DDI_BLEND_INV_SRC_COLOR:
      return PIPE_BLENDFACTOR_INV_SRC_COLOR;
   case D3D10_DDI_BLEND_SRC_ALPHA:
      return PIPE_BLENDFACTOR_SRC_ALPHA;
   case D3D10_DDI_BLEND_INV_SRC_ALPHA:
      return PIPE_BLENDFACTOR_INV_SRC_ALPHA;
   case D3D10_DDI_BLEND_DEST_ALPHA:
      return PIPE_BLENDFACTOR_DST_ALPHA;
   case D3D10_DDI_BLEND_INV_DEST_ALPHA:
      return PIPE_BLENDFACTOR_INV_DST_ALPHA;
   case D3D10_DDI_BLEND_DEST_COLOR:
      return PIPE_BLENDFACTOR_DST_COLOR;
   case D3D10_DDI_BLEND_INV_DEST_COLOR:
      return PIPE_BLENDFACTOR_INV_DST_COLOR;
   case D3D10_DDI_BLEND_SRC_ALPHASAT:
      return PIPE_BLENDFACTOR_SRC_ALPHA_SATURATE;
   case D3D10_DDI_BLEND_BLEND_FACTOR:
      return PIPE_BLENDFACTOR_CONST_COLOR;
   case D3D10_DDI_BLEND_INVBLEND_FACTOR:
      return PIPE_BLENDFACTOR_INV_CONST_COLOR;
   case D3D10_DDI_BLEND_SRC1_COLOR:
      return PIPE_BLENDFACTOR_SRC1_COLOR;
   case D3D10_DDI_BLEND_INV_SRC1_COLOR:
      return PIPE_BLENDFACTOR_INV_SRC1_COLOR;
   case D3D10_DDI_BLEND_SRC1_ALPHA:
      return PIPE_BLENDFACTOR_SRC1_ALPHA;
   case D3D10_DDI_BLEND_INV_SRC1_ALPHA:
      return PIPE_BLENDFACTOR_INV_SRC1_ALPHA;
   default:
      assert(0);
      return PIPE_BLENDFACTOR_ONE;
   }
}


/*
 * ----------------------------------------------------------------------
 *
 * CreateBlendState --
 *
 *    The CreateBlendState function creates a blend state.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
CreateBlendState(D3D10DDI_HDEVICE hDevice,                     // IN
                 __in const D3D10_DDI_BLEND_DESC *pBlendDesc,  // IN
                 D3D10DDI_HBLENDSTATE hBlendState,             // IN
                 D3D10DDI_HRTBLENDSTATE hRTBlendState)         // IN
{
   unsigned i;

   LOG_ENTRYPOINT();

   Device *pDevice = CastDevice(hDevice);
   struct pipe_context *pipe = pDevice->pipe;
   BlendState *pBlendState = CastBlendState(hBlendState);

   struct pipe_blend_state state;
   memset(&state, 0, sizeof state);

   for (i = 0; i < MIN2(PIPE_MAX_COLOR_BUFS, D3D10_DDI_SIMULTANEOUS_RENDER_TARGET_COUNT); ++i) {
      state.rt[i].blend_enable = pBlendDesc->BlendEnable[i];
      state.rt[i].colormask = pBlendDesc->RenderTargetWriteMask[i];

      if (pBlendDesc->BlendEnable[0] != pBlendDesc->BlendEnable[i] ||
          pBlendDesc->RenderTargetWriteMask[0] != pBlendDesc->RenderTargetWriteMask[i]) {
         state.independent_blend_enable = 1;
      }
   }

   state.rt[0].rgb_func = translateBlendOp(pBlendDesc->BlendOp);
   if (pBlendDesc->BlendOp == D3D10_DDI_BLEND_OP_MIN ||
       pBlendDesc->BlendOp == D3D10_DDI_BLEND_OP_MAX) {
      state.rt[0].rgb_src_factor = PIPE_BLENDFACTOR_ONE;
      state.rt[0].rgb_dst_factor = PIPE_BLENDFACTOR_ONE;
   } else {
      state.rt[0].rgb_src_factor = translateBlend(pDevice, pBlendDesc->SrcBlend);
      state.rt[0].rgb_dst_factor = translateBlend(pDevice, pBlendDesc->DestBlend);
   }

   state.rt[0].alpha_func = translateBlendOp(pBlendDesc->BlendOpAlpha);
   if (pBlendDesc->BlendOpAlpha == D3D10_DDI_BLEND_OP_MIN ||
       pBlendDesc->BlendOpAlpha == D3D10_DDI_BLEND_OP_MAX) {
      state.rt[0].alpha_src_factor = PIPE_BLENDFACTOR_ONE;
      state.rt[0].alpha_dst_factor = PIPE_BLENDFACTOR_ONE;
   } else {
      state.rt[0].alpha_src_factor = translateBlend(pDevice, pBlendDesc->SrcBlendAlpha);
      state.rt[0].alpha_dst_factor = translateBlend(pDevice, pBlendDesc->DestBlendAlpha);
   }

   /*
    * Propagate to all the other rendertargets
    */
   for (i = 1; i < MIN2(PIPE_MAX_COLOR_BUFS, D3D10_DDI_SIMULTANEOUS_RENDER_TARGET_COUNT); ++i) {
      state.rt[i].rgb_func = state.rt[0].rgb_func;
      state.rt[i].rgb_src_factor = state.rt[0].rgb_src_factor;
      state.rt[i].rgb_dst_factor = state.rt[0].rgb_dst_factor;
      state.rt[i].alpha_func = state.rt[0].alpha_func;
      state.rt[i].alpha_src_factor = state.rt[0].alpha_src_factor;
      state.rt[i].alpha_dst_factor = state.rt[0].alpha_dst_factor;
   }

   state.alpha_to_coverage = pBlendDesc->AlphaToCoverageEnable;
   state.max_rt = MIN2(PIPE_MAX_COLOR_BUFS, D3D10_DDI_SIMULTANEOUS_RENDER_TARGET_COUNT) - 1;

   memset(pBlendState, 0, sizeof *pBlendState);
   pBlendState->state = state;
   pBlendState->handle = pipe->create_blend_state(pipe, &state);
}


/*
 * ----------------------------------------------------------------------
 *
 * CreateBlendState1 --
 *
 *    The CreateBlendState1 function creates a blend state.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
CreateBlendState1(D3D10DDI_HDEVICE hDevice,                     // IN
                  __in const D3D10_1_DDI_BLEND_DESC *pBlendDesc,  // IN
                  D3D10DDI_HBLENDSTATE hBlendState,             // IN
                  D3D10DDI_HRTBLENDSTATE hRTBlendState)         // IN
{
   LOG_ENTRYPOINT();

   CreateBlendStateLogicOp(hDevice, pBlendDesc, FALSE, PIPE_LOGICOP_COPY, hBlendState);
}


/*
 * Qemu Lightning: CreateBlendState1 with the D3D11.1 logic op (one for all
 * targets in gallium, as D3D11.1 requires when it is enabled).
 */
void
CreateBlendStateLogicOp(D3D10DDI_HDEVICE hDevice, const D3D10_1_DDI_BLEND_DESC *pBlendDesc,
                        BOOL LogicOpEnable, unsigned LogicOpFunc, D3D10DDI_HBLENDSTATE hBlendState)
{
   unsigned i;

   Device *pDevice = CastDevice(hDevice);
   struct pipe_context *pipe = pDevice->pipe;
   BlendState *pBlendState = CastBlendState(hBlendState);

   struct pipe_blend_state state;
   memset(&state, 0, sizeof state);

   state.alpha_to_coverage = pBlendDesc->AlphaToCoverageEnable;
   state.independent_blend_enable = pBlendDesc->IndependentBlendEnable;

   for (i = 0; i < MIN2(PIPE_MAX_COLOR_BUFS, D3D10_DDI_SIMULTANEOUS_RENDER_TARGET_COUNT); ++i) {
      state.rt[i].blend_enable = pBlendDesc->RenderTarget[i].BlendEnable;
      state.rt[i].colormask = pBlendDesc->RenderTarget[i].RenderTargetWriteMask;

      state.rt[i].rgb_func = translateBlendOp(pBlendDesc->RenderTarget[i].BlendOp);
      if (pBlendDesc->RenderTarget[i].BlendOp == D3D10_DDI_BLEND_OP_MIN ||
          pBlendDesc->RenderTarget[i].BlendOp == D3D10_DDI_BLEND_OP_MAX) {
         state.rt[i].rgb_src_factor = PIPE_BLENDFACTOR_ONE;
         state.rt[i].rgb_dst_factor = PIPE_BLENDFACTOR_ONE;
      } else {
         state.rt[i].rgb_src_factor = translateBlend(pDevice, pBlendDesc->RenderTarget[i].SrcBlend);
         state.rt[i].rgb_dst_factor = translateBlend(pDevice, pBlendDesc->RenderTarget[i].DestBlend);
      }

      state.rt[i].alpha_func = translateBlendOp(pBlendDesc->RenderTarget[i].BlendOpAlpha);
      if (pBlendDesc->RenderTarget[i].BlendOpAlpha == D3D10_DDI_BLEND_OP_MIN ||
          pBlendDesc->RenderTarget[i].BlendOpAlpha == D3D10_DDI_BLEND_OP_MAX) {
         state.rt[i].alpha_src_factor = PIPE_BLENDFACTOR_ONE;
         state.rt[i].alpha_dst_factor = PIPE_BLENDFACTOR_ONE;
      } else {
         state.rt[i].alpha_src_factor = translateBlend(pDevice, pBlendDesc->RenderTarget[i].SrcBlendAlpha);
         state.rt[i].alpha_dst_factor = translateBlend(pDevice, pBlendDesc->RenderTarget[i].DestBlendAlpha);
      }
   }

   state.logicop_enable = LogicOpEnable;
   state.logicop_func = LogicOpFunc;
   state.max_rt = MIN2(PIPE_MAX_COLOR_BUFS, D3D10_DDI_SIMULTANEOUS_RENDER_TARGET_COUNT) - 1;

   memset(pBlendState, 0, sizeof *pBlendState);
   pBlendState->state = state;
   pBlendState->handle = pipe->create_blend_state(pipe, &state);
}


static unsigned
remapA8BlendFactor(unsigned factor)
{
   switch (factor) {
   case PIPE_BLENDFACTOR_DST_ALPHA:
      return PIPE_BLENDFACTOR_DST_COLOR;
   case PIPE_BLENDFACTOR_INV_DST_ALPHA:
      return PIPE_BLENDFACTOR_INV_DST_COLOR;
   case PIPE_BLENDFACTOR_SRC_ALPHA_SATURATE:
      return PIPE_BLENDFACTOR_ONE;
   case PIPE_BLENDFACTOR_CONST_COLOR:
      return PIPE_BLENDFACTOR_CONST_ALPHA;
   case PIPE_BLENDFACTOR_INV_CONST_COLOR:
      return PIPE_BLENDFACTOR_INV_CONST_ALPHA;
   case PIPE_BLENDFACTOR_SRC1_COLOR:
      return PIPE_BLENDFACTOR_SRC1_ALPHA;
   case PIPE_BLENDFACTOR_INV_SRC1_COLOR:
      return PIPE_BLENDFACTOR_INV_SRC1_ALPHA;
   default:
      return factor;
   }
}


void
DeleteBlendStateObjects(struct pipe_context *pipe, BlendState *pState)
{
   if (pState->a8_handle) {
      pipe->delete_blend_state(pipe, pState->a8_handle);
      pState->a8_handle = NULL;
      pState->a8_mask = 0;
   }
   pipe->delete_blend_state(pipe, pState->handle);
   pState->handle = NULL;
}


void
BindBlendState(Device *pDevice)
{
   struct pipe_context *pipe = pDevice->pipe;
   BlendState *blend = pDevice->bound_blend ? pDevice->bound_blend : pDevice->default_blend;
   const uint8_t mask = pDevice->a8_rtv_mask;

   pDevice->bound_blend = blend;
   if (!mask) {
      pipe->bind_blend_state(pipe, blend->handle);
      return;
   }

   if (blend->a8_mask != mask || !blend->a8_handle) {
      if (blend->a8_handle) {
         pipe->bind_blend_state(pipe, blend->handle);
         pipe->delete_blend_state(pipe, blend->a8_handle);
         blend->a8_handle = NULL;
         blend->a8_mask = 0;
      }
      struct pipe_blend_state state = blend->state;
      const unsigned max_rts = MIN2(PIPE_MAX_COLOR_BUFS, D3D10_DDI_SIMULTANEOUS_RENDER_TARGET_COUNT);
      if (mask != ((1u << max_rts) - 1u))
         state.independent_blend_enable = 1;
      state.max_rt = max_rts - 1;
      for (unsigned i = 0; i < max_rts; ++i) {
         if (!(mask & (1u << i)))
            continue;
         state.rt[i].colormask = (state.rt[i].colormask & PIPE_MASK_A) ? PIPE_MASK_R : 0;
         state.rt[i].rgb_func = state.rt[i].alpha_func;
         state.rt[i].rgb_src_factor = remapA8BlendFactor(state.rt[i].alpha_src_factor);
         state.rt[i].rgb_dst_factor = remapA8BlendFactor(state.rt[i].alpha_dst_factor);
      }
      blend->a8_handle = pipe->create_blend_state(pipe, &state);
      if (!blend->a8_handle) {
         pipe->bind_blend_state(pipe, blend->handle);
         return;
      }
      blend->a8_mask = mask;
   }
   pipe->bind_blend_state(pipe, blend->a8_handle);
}


/*
 * ----------------------------------------------------------------------
 *
 * DestroyBlendState --
 *
 *    The DestroyBlendState function destroys the specified blend
 *    state object. The blend state object can be destoyed only if
 *    it is not currently bound to a display device.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
DestroyBlendState(D3D10DDI_HDEVICE hDevice,           // IN
                  D3D10DDI_HBLENDSTATE hBlendState)   // IN
{
   LOG_ENTRYPOINT();

   Device *pDevice = CastDevice(hDevice);
   struct pipe_context *pipe = CastPipeContext(hDevice);
   BlendState *pBlendState = CastBlendState(hBlendState);

   /* Qemu Lightning: never delete a bound CSO; the default takes over. */
   if (pDevice->bound_blend == pBlendState) {
      pDevice->bound_blend = pDevice->default_blend;
      BindBlendState(pDevice);
   }
   DeleteBlendStateObjects(pipe, pBlendState);
}


/*
 * ----------------------------------------------------------------------
 *
 * SetBlendState --
 *
 *    The SetBlendState function sets a blend state.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
SetBlendState(D3D10DDI_HDEVICE hDevice,      // IN
              D3D10DDI_HBLENDSTATE hState,   // IN
              const FLOAT pBlendFactor[4],   // IN
              UINT SampleMask)               // IN
{
   LOG_ENTRYPOINT();

   Device *pDevice = CastDevice(hDevice);
   struct pipe_context *pipe = CastPipeContext(hDevice);
   BlendState *pBlendState = CastBlendState(hState);

   /* Qemu Lightning: NULL selects the D3D default state. */
   pDevice->bound_blend = pBlendState ? pBlendState : pDevice->default_blend;
   BindBlendState(pDevice);

   /* The runtime substitutes {1, 1, 1, 1} for a NULL factor; do the same
    * should a NULL pointer ever reach the driver. */
   static const FLOAT default_blend_factor[4] = {1.0f, 1.0f, 1.0f, 1.0f};
   if (!pBlendFactor) {
      pBlendFactor = default_blend_factor;
   }

   struct pipe_blend_color color;
   color.color[0] = pBlendFactor[0];
   color.color[1] = pBlendFactor[1];
   color.color[2] = pBlendFactor[2];
   color.color[3] = pBlendFactor[3];

   pDevice->blend_color = color;
   pipe->set_blend_color(pipe, &color);

   pDevice->output_sample_mask = SampleMask;
   pipe->set_sample_mask(pipe, SampleMask);
}


/*
 * ----------------------------------------------------------------------
 *
 * SetRenderTargets --
 *
 *    Set the rendertargets.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
SetRenderTargets(D3D10DDI_HDEVICE hDevice,                              // IN
                 __in_ecount (NumViews)
                  const D3D10DDI_HRENDERTARGETVIEW *phRenderTargetView, // IN
                 UINT RTargets,                                         // IN
                 UINT ClearTargets,                                     // IN
                 D3D10DDI_HDEPTHSTENCILVIEW hDepthStencilView)          // IN
{
   LOG_ENTRYPOINT();

   Device *pDevice = CastDevice(hDevice);

   pDevice->has_buffer_targets = false;
   pDevice->fb.nr_cbufs = 0;
   uint8_t a8_mask = 0;
   for (unsigned i = 0; i < RTargets; ++i) {
      RenderTargetView *view = CastRenderTargetView(phRenderTargetView[i]);
      pDevice->buffer_render_targets[i] = view && view->buffer ? view : NULL;
      pDevice->has_buffer_targets |= pDevice->buffer_render_targets[i] != NULL;
      struct pipe_surface *psurf = CastPipeRenderTargetView(phRenderTargetView[i]);
      struct pipe_resource *next = psurf && psurf->texture ? psurf->texture : NULL;
      if (next) {
         struct pipe_resource *old = pDevice->fb.cbufs[i].texture;
         pDevice->fb.nr_cbufs = i + 1;
         pDevice->fb.cbufs[i] = *psurf;
         pDevice->fb.cbufs[i].texture = old;
         if (view && view->is_a8_unorm && i < 8)
            a8_mask |= (uint8_t)(1u << i);
      }
      AssignPipeResource(pDevice->pipe, &pDevice->fb.cbufs[i].texture, next);
   }

   for (unsigned i = RTargets; i < PIPE_MAX_COLOR_BUFS; ++i) {
      pDevice->buffer_render_targets[i] = NULL;
      ReleasePipeResource(pDevice->pipe, &pDevice->fb.cbufs[i].texture);
   }
   if (a8_mask != pDevice->a8_rtv_mask) {
      pDevice->a8_rtv_mask = a8_mask;
      BindBlendState(pDevice);
   }

   struct pipe_surface *zsbuf = CastPipeDepthStencilView(hDepthStencilView);
   struct pipe_resource *next_zs = zsbuf && zsbuf->texture ? zsbuf->texture : NULL;
   if (next_zs) {
      struct pipe_resource *old_zs = pDevice->fb.zsbuf.texture;
      pDevice->fb.zsbuf = *zsbuf;
      pDevice->fb.zsbuf.texture = old_zs;
   }
   AssignPipeResource(pDevice->pipe, &pDevice->fb.zsbuf.texture, next_zs);

   /* Qemu Lightning: a D3D11 read-only depth view masks the bound
    * state's writes; D3D10 views have no flags. */
   DepthStencilView *pDSView = CastDepthStencilView(hDepthStencilView);
   UINT read_only = pDSView ? pDSView->read_only : 0;
   if (read_only != pDevice->depth_view_read_only) {
      pDevice->depth_view_read_only = read_only;
      BindDepthStencilState(pDevice);
   }

   /*
    * Calculate the width/height fields for this framebuffer.  D3D10
    * actually specifies that they be identical for all bound views.
    */
   unsigned width, height;
   util_framebuffer_min_size(&pDevice->fb, &width, &height);
   pDevice->fb.width = width;
   pDevice->fb.height = height;

   BindFramebuffer(pDevice);
}


/* Gallium already sets a single-sample color target and SetBlendState owns
 * its mask. Forced or attachment-free passes can override both, so restore
 * through ResolveSamples even if a framebuffer rebind intervenes. */
void
BindFramebuffer(Device *device)
{
   if (device->samples != SampleState::Overridden) {
      const auto &color = device->fb.cbufs[0];
      const auto &depth = device->fb.zsbuf;
      bool simple = device->fb.nr_cbufs == 1 && color.texture &&
                    color.nr_samples <= 1 && color.texture->nr_samples <= 1 &&
                    (!depth.texture || (depth.nr_samples <= 1 && depth.texture->nr_samples <= 1));
      device->samples = simple ? SampleState::Ordinary : SampleState::NeedsCheck;
   }
   device->pipe->set_framebuffer_state(device->pipe, &device->fb);
}


/*
 * ----------------------------------------------------------------------
 *
 * CalcPrivateDepthStencilStateSize --
 *
 *    The CalcPrivateDepthStencilStateSize function determines the size
 *    of the user-mode display driver's private region of memory (that
 *    is, the size of internal driver structures, not the size of the
 *    resource video memory) for a depth stencil state.
 *
 * ----------------------------------------------------------------------
 */

SIZE_T APIENTRY
CalcPrivateDepthStencilStateSize(
   D3D10DDI_HDEVICE hDevice,                                   // IN
   __in const D3D10_DDI_DEPTH_STENCIL_DESC *pDepthStencilDesc) // IN
{
   return sizeof(DepthStencilState);
}


/*
 * ----------------------------------------------------------------------
 *
 * translateComparison --
 *
 *   Translate comparison function from DX10 to gallium representation.
 *
 * ----------------------------------------------------------------------
 */
static uint
translateComparison(D3D10_DDI_COMPARISON_FUNC Func)
{
   switch (Func) {
   case D3D10_DDI_COMPARISON_NEVER:
      return PIPE_FUNC_NEVER;
   case D3D10_DDI_COMPARISON_LESS:
      return PIPE_FUNC_LESS;
   case D3D10_DDI_COMPARISON_EQUAL:
      return PIPE_FUNC_EQUAL;
   case D3D10_DDI_COMPARISON_LESS_EQUAL:
      return PIPE_FUNC_LEQUAL;
   case D3D10_DDI_COMPARISON_GREATER:
      return PIPE_FUNC_GREATER;
   case D3D10_DDI_COMPARISON_NOT_EQUAL:
      return PIPE_FUNC_NOTEQUAL;
   case D3D10_DDI_COMPARISON_GREATER_EQUAL:
      return PIPE_FUNC_GEQUAL;
   case D3D10_DDI_COMPARISON_ALWAYS:
      return PIPE_FUNC_ALWAYS;
   default:
      assert(0);
      return PIPE_FUNC_ALWAYS;
   }
}


/*
 * ----------------------------------------------------------------------
 *
 * translateStencilOp --
 *
 *   Translate stencil op from DX10 to gallium representation.
 *
 * ----------------------------------------------------------------------
 */
static uint
translateStencilOp(D3D10_DDI_STENCIL_OP StencilOp)
{
   switch (StencilOp) {
   case D3D10_DDI_STENCIL_OP_KEEP:
      return PIPE_STENCIL_OP_KEEP;
   case D3D10_DDI_STENCIL_OP_ZERO:
      return PIPE_STENCIL_OP_ZERO;
   case D3D10_DDI_STENCIL_OP_REPLACE:
      return PIPE_STENCIL_OP_REPLACE;
   case D3D10_DDI_STENCIL_OP_INCR_SAT:
      return PIPE_STENCIL_OP_INCR;
   case D3D10_DDI_STENCIL_OP_DECR_SAT:
      return PIPE_STENCIL_OP_DECR;
   case D3D10_DDI_STENCIL_OP_INVERT:
      return PIPE_STENCIL_OP_INVERT;
   case D3D10_DDI_STENCIL_OP_INCR:
      return PIPE_STENCIL_OP_INCR_WRAP;
   case D3D10_DDI_STENCIL_OP_DECR:
      return PIPE_STENCIL_OP_DECR_WRAP;
   default:
      assert(0);
      return PIPE_STENCIL_OP_KEEP;
   }
}


/*
 * ----------------------------------------------------------------------
 *
 * CreateDepthStencilState --
 *
 *    The CreateDepthStencilState function creates a depth stencil state.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
CreateDepthStencilState(
   D3D10DDI_HDEVICE hDevice,                                   // IN
   __in const D3D10_DDI_DEPTH_STENCIL_DESC *pDepthStencilDesc, // IN
   D3D10DDI_HDEPTHSTENCILSTATE hDepthStencilState,             // IN
   D3D10DDI_HRTDEPTHSTENCILSTATE hRTDepthStencilState)         // IN
{
   LOG_ENTRYPOINT();

   struct pipe_context *pipe = CastPipeContext(hDevice);
   DepthStencilState *pDepthStencilState = CastDepthStencilState(hDepthStencilState);

   struct pipe_depth_stencil_alpha_state state;
   memset(&state, 0, sizeof state);

   /* Depth. */
   state.depth_enabled = (pDepthStencilDesc->DepthEnable ? 1 : 0);
   state.depth_writemask = (pDepthStencilDesc->DepthWriteMask ? 1 : 0);
   state.depth_func = translateComparison(pDepthStencilDesc->DepthFunc);

   /* Stencil. */
   if (pDepthStencilDesc->StencilEnable) {
      struct pipe_stencil_state *face0 = &state.stencil[0];
      struct pipe_stencil_state *face1 = &state.stencil[1];

      face0->enabled   = 1;
      face0->func      = translateComparison(pDepthStencilDesc->FrontFace.StencilFunc);
      face0->fail_op   = translateStencilOp(pDepthStencilDesc->FrontFace.StencilFailOp);
      face0->zpass_op  = translateStencilOp(pDepthStencilDesc->FrontFace.StencilPassOp);
      face0->zfail_op  = translateStencilOp(pDepthStencilDesc->FrontFace.StencilDepthFailOp);
      face0->valuemask = pDepthStencilDesc->StencilReadMask;
      face0->writemask = pDepthStencilDesc->StencilWriteMask;

      face1->enabled   = 1;
      face1->func      = translateComparison(pDepthStencilDesc->BackFace.StencilFunc);
      face1->fail_op   = translateStencilOp(pDepthStencilDesc->BackFace.StencilFailOp);
      face1->zpass_op  = translateStencilOp(pDepthStencilDesc->BackFace.StencilPassOp);
      face1->zfail_op  = translateStencilOp(pDepthStencilDesc->BackFace.StencilDepthFailOp);
      face1->valuemask = pDepthStencilDesc->StencilReadMask;
      face1->writemask = pDepthStencilDesc->StencilWriteMask;
#if MESA_DEBUG
      if (!pDepthStencilDesc->FrontEnable) {
         ASSERT(face0->func == PIPE_FUNC_ALWAYS);
         ASSERT(face0->fail_op == PIPE_STENCIL_OP_KEEP);
         ASSERT(face0->zpass_op == PIPE_STENCIL_OP_KEEP);
         ASSERT(face0->zfail_op == PIPE_STENCIL_OP_KEEP);
      }

      if (!pDepthStencilDesc->BackEnable) {
         ASSERT(face1->func == PIPE_FUNC_ALWAYS);
         ASSERT(face1->fail_op == PIPE_STENCIL_OP_KEEP);
         ASSERT(face1->zpass_op == PIPE_STENCIL_OP_KEEP);
         ASSERT(face1->zfail_op == PIPE_STENCIL_OP_KEEP);
      }
#endif
   }

   pDepthStencilState->handle =
      pipe->create_depth_stencil_alpha_state(pipe, &state);
   /* Qemu Lightning: kept for the read-only depth view variants. */
   pDepthStencilState->desc = state;
   memset(pDepthStencilState->read_only_variants, 0,
          sizeof pDepthStencilState->read_only_variants);
}


/*
 * ----------------------------------------------------------------------
 *
 * DestroyDepthStencilState --
 *
 *    The DestroyDepthStencilState function destroy a depth stencil state.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
DestroyDepthStencilState(D3D10DDI_HDEVICE hDevice,                         // IN
                         D3D10DDI_HDEPTHSTENCILSTATE hDepthStencilState)   // IN
{
   LOG_ENTRYPOINT();

   Device *pDevice = CastDevice(hDevice);
   struct pipe_context *pipe = CastPipeContext(hDevice);
   DepthStencilState *pDepthStencilState = CastDepthStencilState(hDepthStencilState);

   /* Qemu Lightning: never delete a bound CSO (or variant); the default
    * takes over. */
   if (pDevice->bound_depth_stencil == pDepthStencilState) {
      pDevice->bound_depth_stencil = pDevice->default_depth_stencil;
      BindDepthStencilState(pDevice);
   }
   DeleteDepthStencilStateObjects(pipe, pDepthStencilState);
}


/*
 * ----------------------------------------------------------------------
 *
 * DeleteDepthStencilStateObjects --
 *
 *    Qemu Lightning: delete a depth-stencil state's CSO and its
 *    read-only variants.  The caller makes sure none is bound.
 *
 * ----------------------------------------------------------------------
 */

void
DeleteDepthStencilStateObjects(struct pipe_context *pipe, DepthStencilState *pState)
{
   for (unsigned i = 0; i < DEPTH_STENCIL_VARIANTS; ++i) {
      if (pState->read_only_variants[i]) {
         pipe->delete_depth_stencil_alpha_state(pipe, pState->read_only_variants[i]);
         pState->read_only_variants[i] = NULL;
      }
   }
   pipe->delete_depth_stencil_alpha_state(pipe, pState->handle);
}


/*
 * ----------------------------------------------------------------------
 *
 * BindDepthStencilState --
 *
 *    Qemu Lightning: bind the device's depth-stencil state, or the
 *    variant without depth and/or stencil writes when the bound D3D11
 *    depth view is read-only.  No state means the device default.
 *
 * ----------------------------------------------------------------------
 */

void
BindDepthStencilState(Device *pDevice)
{
   struct pipe_context *pipe = pDevice->pipe;
   DepthStencilState *pState = pDevice->bound_depth_stencil;
   UINT read_only = pDevice->depth_view_read_only & (DEPTH_STENCIL_VARIANTS - 1);

   if (!pState) {
      pState = pDevice->bound_depth_stencil = pDevice->default_depth_stencil;
   }
   if (!read_only) {
      pipe->bind_depth_stencil_alpha_state(pipe, pState->handle);
      return;
   }

   if (!pState->read_only_variants[read_only]) {
      struct pipe_depth_stencil_alpha_state state = pState->desc;
      if (read_only & D3D11_DDI_CREATE_DSV_READ_ONLY_DEPTH) {
         state.depth_writemask = 0;
      }
      if (read_only & D3D11_DDI_CREATE_DSV_READ_ONLY_STENCIL) {
         state.stencil[0].writemask = 0;
         state.stencil[1].writemask = 0;
      }
      pState->read_only_variants[read_only] =
         pipe->create_depth_stencil_alpha_state(pipe, &state);
   }
   pipe->bind_depth_stencil_alpha_state(pipe, pState->read_only_variants[read_only]);
}


/*
 * ----------------------------------------------------------------------
 *
 * SetDepthStencilState --
 *
 *    The SetDepthStencilState function sets a depth-stencil state.
 *
 * ----------------------------------------------------------------------
 */

void APIENTRY
SetDepthStencilState(D3D10DDI_HDEVICE hDevice,           // IN
                     D3D10DDI_HDEPTHSTENCILSTATE hState, // IN
                     UINT StencilRef)                    // IN
{
   LOG_ENTRYPOINT();

   Device *pDevice = CastDevice(hDevice);
   struct pipe_context *pipe = CastPipeContext(hDevice);
   struct pipe_stencil_ref psr;

   psr.ref_value[0] = StencilRef;
   psr.ref_value[1] = StencilRef;

   /* Qemu Lightning: binds the read-only variant when needed. */
   pDevice->bound_depth_stencil = CastDepthStencilState(hState);
   BindDepthStencilState(pDevice);
   pipe->set_stencil_ref(pipe, psr);
}

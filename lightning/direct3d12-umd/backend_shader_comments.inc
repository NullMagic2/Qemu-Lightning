/* SPDX-License-Identifier: MIT
 * Immutable CPU shader data shared by source modules and baked pipelines.
 * A retained comment never retains a Vulkan shader module or compiler buffer. */
#include "backend_spirv_opcode_names.h"
struct shader_comment {
    atomic_uint references;
    SIZE_T bytes;
    UINT execution_model;
    uint64_t sampled_images,samplers,root_uniforms,storage_srvs,storage_uavs,buffer_bounds;
    QLDX12_DESCRIPTOR_WINDOW windows[256];
    BOOL rasterizer_discard;
    BYTE *native_metadata;SIZE_T native_metadata_bytes;
    UINT words[];
};
uintptr_t ql_dx12_vk_shader_comment_retain(uintptr_t handle,VkDevice device){
    const struct shader_owner *owner=(const void*)handle;
    if(!owner||owner->device!=device||!owner->comment)return 0;
    struct shader_comment *comment=owner->comment;
    atomic_fetch_add_explicit(&comment->references,1,memory_order_relaxed);
    return (uintptr_t)comment;
}
void ql_dx12_shader_comment_release(uintptr_t handle){
    struct shader_comment *comment=(void*)handle;
    if(comment&&atomic_fetch_sub_explicit(&comment->references,1,memory_order_acq_rel)==1){if(comment->native_metadata)HeapFree(GetProcessHeap(),0,comment->native_metadata);HeapFree(GetProcessHeap(),0,comment);}
}
struct comment_writer {uint16_t *buffer;SIZE_T count;};
static void comment_text(struct comment_writer *writer,const char *text){UINT length=0;
#ifdef _WIN32
    length=(UINT)lstrlenA(text);
#else
    length=(UINT)strlen(text);
#endif
    if(writer->buffer)for(UINT i=0;i<length;++i)writer->buffer[writer->count+i]=(uint16_t)(BYTE)text[i];writer->count+=length;}
static void comment_hex(struct comment_writer *writer,UINT value){
    char text[11]="0x00000000";const char digits[]="0123456789abcdef";
    for(UINT i=0;i<8;++i)text[9-i]=digits[(value>>(i*4))&15];comment_text(writer,text);
}
static void comment_document(struct comment_writer *writer,UINT count,const uintptr_t *handles){
    const char *stages[]={"vertex","hull","domain","geometry","pixel","compute"};
    comment_text(writer,"<?xml version=\"1.0\"?><ShaderComments version=\"1\">\n");
    for(UINT stage=0;stage<count;++stage){
        const struct shader_comment *comment=(const void*)handles[stage];if(!comment)continue;
        comment_text(writer,"<Shader stage=\"");comment_text(writer,comment->execution_model<6?stages[comment->execution_model]:"unknown");comment_text(writer,"\" representation=\"SPIR-V compiled input\"><![CDATA[\n");
        comment_text(writer,"; SPIR-V version ");comment_hex(writer,comment->words[1]);comment_text(writer,"; generator ");comment_hex(writer,comment->words[2]);comment_text(writer,"; bound ");comment_hex(writer,comment->words[3]);comment_text(writer,"\n");
        for(SIZE_T at=5;at<comment->bytes/4;){const UINT size=comment->words[at]>>16,opcode=comment->words[at]&65535;if(!size||size>comment->bytes/4-at)break;
            comment_text(writer,ql_dx12_spirv_opcode_name(opcode));comment_text(writer," [");comment_hex(writer,opcode);comment_text(writer,"]");
            for(UINT word=1;word<size;++word){comment_text(writer," ");comment_hex(writer,comment->words[at+word]);}comment_text(writer,"\n");at+=size;
        }
        comment_text(writer,"]]></Shader>\n");
    }
    comment_text(writer,"</ShaderComments>");
}
HRESULT ql_dx12_shader_comments(UINT count,const uintptr_t *handles,uint16_t *buffer,SIZE_T *characters){
    if(!characters||!handles||!count)return E_INVALIDARG;
    struct comment_writer writer={0};comment_document(&writer,count,handles);const SIZE_T required=writer.count+1;
    if(!buffer){*characters=required;return S_OK;}
    if(*characters<required){*characters=required;return (HRESULT)0x887a0003u;}
    writer.buffer=buffer;writer.count=0;comment_document(&writer,count,handles);buffer[writer.count]=0;*characters=required;return S_OK;
}

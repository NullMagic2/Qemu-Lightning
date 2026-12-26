/* Reusable copied DDI operations. No caller array or data pointer is retained. */
enum bundle_operation {B_PIPELINE=1,B_ROOT,B_VALUES,B_DESCRIPTOR,B_TABLE,B_HEAPS,B_TOPOLOGY,B_BLEND,B_STENCIL,B_VERTEX,B_INDEX,B_DRAW,B_INDEXED,B_DISPATCH,B_INDIRECT,B_CLEAR_ROOT,B_MARKER};
struct bundle_command {uintptr_t next;UINT operation,count;UINT64 args[8];UINT64 data[];};
static struct bundle_command *bundle_new(UINT operation,SIZE_T bytes){
    struct bundle_command *c=ql_dx12_native_recording_allocate(offsetof(struct bundle_command,data)+bytes);
    if(c){ZeroMemory(c,offsetof(struct bundle_command,data)+bytes);c->operation=operation;}return c;
}
static HRESULT bundle_key(void *storage,UINT kind,UINT64 *key){return ql_dx12_native_cookie_for(storage,kind,key);}
static HRESULT bundle_check(UINT64 storage,UINT kind,UINT64 key){UINT64 current=0;HRESULT s=bundle_key((void*)(uintptr_t)storage,kind,&current);return FAILED(s)?s:current==key?S_OK:E_INVALIDARG;}
static void bundle_save(D3D12DDI_HCOMMANDLIST list,struct bundle_command *command,HRESULT status){
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};UINT64 cookie;
    HRESULT owner=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);
    if(FAILED(owner)){if(command)ql_dx12_native_recording_free(command);return;}
    if(SUCCEEDED(status)&&!command)status=E_OUTOFMEMORY;
    if(SUCCEEDED(status))status=ql_dx12_native_bundle_append((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)command);
    if(FAILED(status)){if(command)ql_dx12_native_recording_free(command);ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);}
    finish_list_notification(&lease,list,cookie,status);
}
static void APIENTRY bundle_pipeline(D3D12DDI_HCOMMANDLIST list,D3D12DDI_HPIPELINESTATE pso){
    struct bundle_command *c=bundle_new(B_PIPELINE,0);HRESULT s=S_OK;UINT64 cookie=0;
    if(c){c->args[0]=(uintptr_t)pso.pDrvPrivate;s=bundle_key(pso.pDrvPrivate,QLDX12_NATIVE_KIND_PIPELINE_STATE,&c->args[1]);if(SUCCEEDED(s))s=bundle_key(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie);if(SUCCEEDED(s))s=ql_dx12_native_bundle_pipeline((uintptr_t)list.pDrvPrivate,cookie,c->args[0],c->args[1]);}bundle_save(list,c,s);
}
static void bundle_root(D3D12DDI_HCOMMANDLIST list,D3D12DDI_HROOTSIGNATURE root,UINT graphics){struct bundle_command *c=bundle_new(B_ROOT,0);HRESULT s=S_OK;if(c){c->args[0]=graphics;c->args[1]=(uintptr_t)root.pDrvPrivate;s=bundle_key(root.pDrvPrivate,QLDX12_NATIVE_KIND_ROOT_SIGNATURE,&c->args[2]);}bundle_save(list,c,s);}
static void APIENTRY bundle_graphics_root(D3D12DDI_HCOMMANDLIST l,D3D12DDI_HROOTSIGNATURE r){bundle_root(l,r,1);}
static void APIENTRY bundle_compute_root(D3D12DDI_HCOMMANDLIST l,D3D12DDI_HROOTSIGNATURE r){bundle_root(l,r,0);}
static void bundle_values(D3D12DDI_HCOMMANDLIST l,UINT p,UINT n,const void *data,UINT offset,UINT graphics){
    BOOL valid=n<=64&&(!n||data);struct bundle_command *c=valid?bundle_new(B_VALUES,(SIZE_T)n*4):NULL;
    if(c){c->count=n;c->args[0]=graphics;c->args[1]=p;c->args[2]=offset;if(n)CopyMemory(c->data,data,(SIZE_T)n*4);}bundle_save(l,c,valid?S_OK:E_INVALIDARG);
}
static void APIENTRY bundle_graphics_values(D3D12DDI_HCOMMANDLIST l,UINT p,UINT n,const void *v,UINT o){bundle_values(l,p,n,v,o,1);}
static void APIENTRY bundle_compute_values(D3D12DDI_HCOMMANDLIST l,UINT p,UINT n,const void *v,UINT o){bundle_values(l,p,n,v,o,0);}
static void APIENTRY bundle_graphics_value(D3D12DDI_HCOMMANDLIST l,UINT p,UINT v,UINT o){bundle_values(l,p,1,&v,o,1);}
static void APIENTRY bundle_compute_value(D3D12DDI_HCOMMANDLIST l,UINT p,UINT v,UINT o){bundle_values(l,p,1,&v,o,0);}
static void bundle_descriptor(D3D12DDI_HCOMMANDLIST l,UINT p,UINT64 a,UINT kind,UINT graphics){struct bundle_command*c=bundle_new(B_DESCRIPTOR,0);if(c){c->args[0]=graphics;c->args[1]=p;c->args[2]=a;c->args[3]=kind;}bundle_save(l,c,S_OK);}
#define BUNDLE_DESCRIPTOR(name,kind,graphics) static void APIENTRY name(D3D12DDI_HCOMMANDLIST l,UINT p,D3D12DDI_GPU_VIRTUAL_ADDRESS a){bundle_descriptor(l,p,a,kind,graphics);}
BUNDLE_DESCRIPTOR(bundle_graphics_cbv,2,1) BUNDLE_DESCRIPTOR(bundle_compute_cbv,2,0)
BUNDLE_DESCRIPTOR(bundle_graphics_srv,3,1) BUNDLE_DESCRIPTOR(bundle_compute_srv,3,0)
BUNDLE_DESCRIPTOR(bundle_graphics_uav,4,1) BUNDLE_DESCRIPTOR(bundle_compute_uav,4,0)
#undef BUNDLE_DESCRIPTOR
static void bundle_table(D3D12DDI_HCOMMANDLIST l,UINT p,D3D12DDI_GPU_DESCRIPTOR_HANDLE h,UINT graphics){struct bundle_command*c=bundle_new(B_TABLE,0);if(c){c->args[0]=graphics;c->args[1]=p;c->args[2]=h.ptr;}bundle_save(l,c,S_OK);}
static void APIENTRY bundle_graphics_table(D3D12DDI_HCOMMANDLIST l,UINT p,D3D12DDI_GPU_DESCRIPTOR_HANDLE h){bundle_table(l,p,h,1);}
static void APIENTRY bundle_compute_table(D3D12DDI_HCOMMANDLIST l,UINT p,D3D12DDI_GPU_DESCRIPTOR_HANDLE h){bundle_table(l,p,h,0);}
static void APIENTRY bundle_heaps(D3D12DDI_HCOMMANDLIST l,UINT n,D3D12DDI_HDESCRIPTORHEAP *h){
    BOOL valid=n<=2&&(!n||h);struct bundle_command*c=valid?bundle_new(B_HEAPS,0):NULL;HRESULT s=valid?S_OK:E_INVALIDARG;
    if(c){c->count=n;for(UINT i=0;i<n&&SUCCEEDED(s);++i){c->args[i*2]=(uintptr_t)h[i].pDrvPrivate;s=bundle_key(h[i].pDrvPrivate,QLDX12_NATIVE_KIND_DESCRIPTOR_HEAP,&c->args[i*2+1]);}}bundle_save(l,c,s);
}
static void APIENTRY bundle_topology(D3D12DDI_HCOMMANDLIST l,D3D12DDI_PRIMITIVE_TOPOLOGY value){struct bundle_command*c=bundle_new(B_TOPOLOGY,0);if(c)c->args[0]=value;bundle_save(l,c,S_OK);}
static void APIENTRY bundle_blend(D3D12DDI_HCOMMANDLIST l,const FLOAT value[4]){struct bundle_command*c=bundle_new(B_BLEND,16);if(c){if(value)CopyMemory(c->data,value,16);else{FLOAT defaults[4]={1,1,1,1};CopyMemory(c->data,defaults,16);}}bundle_save(l,c,S_OK);}
static void APIENTRY bundle_stencil(D3D12DDI_HCOMMANDLIST l,UINT value){struct bundle_command*c=bundle_new(B_STENCIL,0);if(c)c->args[0]=value;bundle_save(l,c,S_OK);}
static void APIENTRY bundle_vertices(D3D12DDI_HCOMMANDLIST l,UINT start,UINT n,const D3D12DDI_VERTEX_BUFFER_VIEW *views){
    BOOL valid=start<=32&&n<=32-start;struct bundle_command*c=valid?bundle_new(B_VERTEX,(SIZE_T)n*sizeof(*views)):NULL;
    if(c){c->args[0]=start;c->count=n;if(views&&n)CopyMemory(c->data,views,(SIZE_T)n*sizeof(*views));}bundle_save(l,c,valid?S_OK:E_INVALIDARG);
}
static void APIENTRY bundle_index(D3D12DDI_HCOMMANDLIST l,const D3D12DDI_INDEX_BUFFER_VIEW *view){struct bundle_command*c=bundle_new(B_INDEX,view?sizeof(*view):0);if(c){c->count=view?1:0;if(view)CopyMemory(c->data,view,sizeof(*view));}bundle_save(l,c,S_OK);}
static void APIENTRY bundle_draw(D3D12DDI_HCOMMANDLIST l,UINT v,UINT i,UINT first,UINT instance){struct bundle_command*c=bundle_new(B_DRAW,0);if(c){c->args[0]=v;c->args[1]=i;c->args[2]=first;c->args[3]=instance;}bundle_save(l,c,S_OK);}
static void APIENTRY bundle_indexed(D3D12DDI_HCOMMANDLIST l,UINT v,UINT i,UINT first,INT base,UINT instance){struct bundle_command*c=bundle_new(B_INDEXED,0);if(c){c->args[0]=v;c->args[1]=i;c->args[2]=first;c->args[3]=(UINT)base;c->args[4]=instance;}bundle_save(l,c,S_OK);}
static void APIENTRY bundle_dispatch(D3D12DDI_HCOMMANDLIST l,UINT x,UINT y,UINT z){struct bundle_command*c=bundle_new(B_DISPATCH,0);if(c){c->args[0]=x;c->args[1]=y;c->args[2]=z;}bundle_save(l,c,S_OK);}
static void APIENTRY bundle_indirect(D3D12DDI_HCOMMANDLIST l,D3D12DDI_HCOMMANDSIGNATURE signature,UINT n,D3D12DDIARG_BUFFER_PLACEMENT a,D3D12DDIARG_BUFFER_PLACEMENT b){
    struct bundle_command*c=bundle_new(B_INDIRECT,sizeof(a)*2);HRESULT s=S_OK;if(c){c->count=n;c->args[0]=(uintptr_t)signature.pDrvPrivate;s=bundle_key(signature.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_SIGNATURE,&c->args[1]);if(SUCCEEDED(s))s=bundle_key(a.BaseAddress.UMD.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&c->args[2]);if(SUCCEEDED(s)&&b.BaseAddress.UMD.hResource.pDrvPrivate)s=bundle_key(b.BaseAddress.UMD.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&c->args[3]);D3D12DDIARG_BUFFER_PLACEMENT *v=(void*)c->data;v[0]=a;v[1]=b;}bundle_save(l,c,s);
}
static void APIENTRY bundle_clear_root(D3D12DDI_HCOMMANDLIST l){bundle_save(l,bundle_new(B_CLEAR_ROOT,0),S_OK);}
static void APIENTRY bundle_marker(D3D12DDI_HCOMMANDLIST list,UINT64 marker){struct bundle_command*c=bundle_new(B_MARKER,0);if(c)c->args[0]=marker;bundle_save(list,c,S_OK);}
static uintptr_t bundle_recording_table(void){
    static const D3D12DDI_COMMAND_LIST_FUNCS_3D_0003 table={
        .pfnCloseCommandList=list_close,.pfnResetCommandList=reset_command_list,.pfnDrawInstanced=bundle_draw,.pfnDrawIndexedInstanced=bundle_indexed,.pfnDispatch=bundle_dispatch,.pfnExecuteIndirect=bundle_indirect,
        .pfnIaSetTopology=bundle_topology,.pfnOmSetBlendFactor=bundle_blend,.pfnOmSetStencilRef=bundle_stencil,.pfnSetPipelineState=bundle_pipeline,.pfnSetDescriptorHeaps=bundle_heaps,
        .pfnSetComputeRootSignature=bundle_compute_root,.pfnSetGraphicsRootSignature=bundle_graphics_root,.pfnSetComputeRootDescriptorTable=bundle_compute_table,.pfnSetGraphicsRootDescriptorTable=bundle_graphics_table,
        .pfnSetComputeRoot32BitConstant=bundle_compute_value,.pfnSetGraphicsRoot32BitConstant=bundle_graphics_value,.pfnSetComputeRoot32BitConstants=bundle_compute_values,.pfnSetGraphicsRoot32BitConstants=bundle_graphics_values,
        .pfnSetComputeRootConstantBufferView=bundle_compute_cbv,.pfnSetGraphicsRootConstantBufferView=bundle_graphics_cbv,.pfnSetComputeRootShaderResourceView=bundle_compute_srv,.pfnSetGraphicsRootShaderResourceView=bundle_graphics_srv,.pfnSetComputeRootUnorderedAccessView=bundle_compute_uav,.pfnSetGraphicsRootUnorderedAccessView=bundle_graphics_uav,
        .pfnSetMarker=bundle_marker,.pfnIASetIndexBuffer=bundle_index,.pfnIASetVertexBuffers=bundle_vertices,.pfnClearRootArguments=bundle_clear_root};
    return (uintptr_t)&table;
}
static HRESULT bundle_replay(D3D12DDI_HCOMMANDLIST parent,UINT64 cookie,const struct bundle_command *c,BOOL *reported){
    HRESULT s=S_OK;D3D12DDI_GPU_DESCRIPTOR_HANDLE handle={c->args[2]};
    switch(c->operation){
    case B_PIPELINE:s=bundle_check(c->args[0],QLDX12_NATIVE_KIND_PIPELINE_STATE,c->args[1]);if(SUCCEEDED(s))r0_set_pipeline(parent,(D3D12DDI_HPIPELINESTATE){(void*)(uintptr_t)c->args[0]});break;
    case B_ROOT:s=bundle_check(c->args[1],QLDX12_NATIVE_KIND_ROOT_SIGNATURE,c->args[2]);if(SUCCEEDED(s))set_root_kind(parent,(D3D12DDI_HROOTSIGNATURE){(void*)(uintptr_t)c->args[1]},(BOOL)c->args[0]);break;
    case B_VALUES:if(c->args[0])graphics_root_values(parent,(UINT)c->args[1],c->count,c->data,(UINT)c->args[2]);else compute_root_values(parent,(UINT)c->args[1],c->count,c->data,(UINT)c->args[2]);break;
    case B_DESCRIPTOR:if(c->args[3]==2)root_cbv(parent,(UINT)c->args[1],c->args[2],(BOOL)c->args[0]);else if(c->args[3]==3)root_srv(parent,(UINT)c->args[1],c->args[2],(BOOL)c->args[0]);else root_uav(parent,(UINT)c->args[1],c->args[2],(BOOL)c->args[0]);break;
    case B_TABLE:root_descriptor_table(parent,(UINT)c->args[1],handle,(BOOL)c->args[0]);break;
    case B_HEAPS:for(UINT i=0;i<c->count&&SUCCEEDED(s);++i)s=bundle_check(c->args[i*2],QLDX12_NATIVE_KIND_DESCRIPTOR_HEAP,c->args[i*2+1]);if(SUCCEEDED(s))s=ql_dx12_native_bundle_match_heaps((uintptr_t)parent.pDrvPrivate,cookie,c->count,c->args);break;
    case B_TOPOLOGY:direct_topology(parent,(D3D12DDI_PRIMITIVE_TOPOLOGY)c->args[0]);break;
    case B_BLEND:set_blend_factor(parent,(const FLOAT*)c->data);break;
    case B_STENCIL:QemuLightningInternalSetNativeStencilReference(parent,(UINT)c->args[0]);break;
    case B_VERTEX:set_vertex_buffers(parent,(UINT)c->args[0],c->count,(const D3D12DDI_VERTEX_BUFFER_VIEW*)c->data);break;
    case B_INDEX:set_index_buffer(parent,c->count?(const D3D12DDI_INDEX_BUFFER_VIEW*)c->data:NULL);break;
    case B_DRAW:draw_instanced(parent,(UINT)c->args[0],(UINT)c->args[1],(UINT)c->args[2],(UINT)c->args[3]);break;
    case B_INDEXED:draw_indexed(parent,(UINT)c->args[0],(UINT)c->args[1],(UINT)c->args[2],(INT)(UINT)c->args[3],(UINT)c->args[4]);break;
    case B_DISPATCH:dispatch(parent,(UINT)c->args[0],(UINT)c->args[1],(UINT)c->args[2]);break;
    case B_INDIRECT:{const D3D12DDIARG_BUFFER_PLACEMENT *v=(const void*)c->data;s=bundle_check(c->args[0],QLDX12_NATIVE_KIND_COMMAND_SIGNATURE,c->args[1]);if(SUCCEEDED(s))s=bundle_check((uintptr_t)v[0].BaseAddress.UMD.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,c->args[2]);if(SUCCEEDED(s)&&v[1].BaseAddress.UMD.hResource.pDrvPrivate)s=bundle_check((uintptr_t)v[1].BaseAddress.UMD.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,c->args[3]);if(SUCCEEDED(s))execute_indirect(parent,(D3D12DDI_HCOMMANDSIGNATURE){(void*)(uintptr_t)c->args[0]},c->count,v[0],v[1]);break;}
    case B_CLEAR_ROOT:clear_root_arguments(parent);break;
    case B_MARKER:r0_marker(parent,c->args[0]);break;
    default:return E_INVALIDARG;
    }
    if(FAILED(s))return s;s=ql_dx12_native_bundle_replay_status((uintptr_t)parent.pDrvPrivate,cookie);if(FAILED(s))*reported=TRUE;return s;
}
static void APIENTRY execute_bundle(D3D12DDI_HCOMMANDLIST parent,D3D12DDI_HCOMMANDLIST bundle){
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};UINT64 cookie,bundle_cookie;uintptr_t head=0;BOOL reported=FALSE;
    HRESULT s=child(parent.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(s))return;
    s=bundle_key(bundle.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&bundle_cookie);
    if(SUCCEEDED(s))s=ql_dx12_native_bundle_begin((uintptr_t)parent.pDrvPrivate,cookie,(uintptr_t)bundle.pDrvPrivate,bundle_cookie,&head);
    if(SUCCEEDED(s)){
        for(const struct bundle_command *c=(void*)head;c&&SUCCEEDED(s);c=(void*)c->next)s=bundle_replay(parent,cookie,c,&reported);
        ql_dx12_native_bundle_end((uintptr_t)parent.pDrvPrivate,cookie,(uintptr_t)bundle.pDrvPrivate,bundle_cookie);
    }
    if(FAILED(s))ql_dx12_native_copy_list_poison((uintptr_t)parent.pDrvPrivate,cookie);
    if(reported)ql_dx12_native_callback_end(&lease);else finish_list_notification(&lease,parent,cookie,s);
}

static void APIENTRY r0_stencil(D3D12DDI_HCOMMANDLIST list,UINT value){BUNDLE_FORWARD(list,pfnOmSetStencilRef,list,value);QemuLightningInternalSetNativeStencilReference(list,value);}

/* Private descriptor class membership; roots and bounds remain logical. */
#pragma once
#include <stdint.h>
typedef struct QLDX12_DESCRIPTOR_WINDOW {uint16_t first,count;uint64_t bits[2];} QLDX12_DESCRIPTOR_WINDOW;
_Static_assert(sizeof(QLDX12_DESCRIPTOR_WINDOW)==24,"private descriptor class layout");
static inline uint32_t ql_dx12_mask_count(uint64_t value){
    value-=(value>>1)&UINT64_C(0x5555555555555555);
    value=(value&UINT64_C(0x3333333333333333))+((value>>2)&UINT64_C(0x3333333333333333));
    value=(value+(value>>4))&UINT64_C(0x0f0f0f0f0f0f0f0f);
    return (uint32_t)((value*UINT64_C(0x0101010101010101))>>56);
}
static inline void ql_dx12_window_refresh(QLDX12_DESCRIPTOR_WINDOW *window){
    window->count=(uint16_t)(ql_dx12_mask_count(window->bits[0])+ql_dx12_mask_count(window->bits[1]));window->first=0;
    if(window->count)while(!(window->bits[window->first/64]&(UINT64_C(1)<<(window->first%64))))++window->first;
}
static inline void ql_dx12_window_add(QLDX12_DESCRIPTOR_WINDOW *window,uint32_t first,uint32_t count){
    for(uint32_t i=first;i<first+count;++i)window->bits[i/64]|=UINT64_C(1)<<(i%64);
    ql_dx12_window_refresh(window);
}
static inline void ql_dx12_window_merge(QLDX12_DESCRIPTOR_WINDOW *window,const QLDX12_DESCRIPTOR_WINDOW *other){
    window->bits[0]|=other->bits[0];window->bits[1]|=other->bits[1];ql_dx12_window_refresh(window);
}
static inline uint32_t ql_dx12_window_has(const QLDX12_DESCRIPTOR_WINDOW *window,uint32_t element){
    if(!(window->bits[0]|window->bits[1]))return element>=window->first && element<window->first+window->count;
    return (uint32_t)((window->bits[element/64]>>(element%64))&1);
}
static inline uint32_t ql_dx12_window_rank(const QLDX12_DESCRIPTOR_WINDOW *window,uint32_t element){
    if(!(window->bits[0]|window->bits[1]))return element-window->first;
    return (element>=64?ql_dx12_mask_count(window->bits[0]):0)+ql_dx12_mask_count(window->bits[element/64]&((UINT64_C(1)<<(element%64))-1));
}
static inline uint32_t ql_dx12_window_count(const QLDX12_DESCRIPTOR_WINDOW *windows,uint32_t binding,uint32_t fallback)
{return windows && windows[binding].count?windows[binding].count:fallback;}

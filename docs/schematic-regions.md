# 原理图分区与自动走线

在画布工具栏点「分区 → 自动分区」，按功率级、反馈控制、环路测量生成框。也可以框选元件后点「分区」，输入名称并按 Enter。自动分区会替换现有分区，可用 Ctrl+Z 撤销。分区与可折叠子电路相互独立，不改变网表。

## 给 AI 的接口

先调用 `get_schematic` 读取元件 ID 和当前分区，再调用 `set_regions` 一次提交完整分区列表。下面的参数对应插入环路套件后的闭环 Buck 样例。

```json
{
  "regions": [
    {"id":"power","name":"功率级","members":["V1","S1","D1","L1","C1","R1"]},
    {"id":"filter","name":"输出滤波","members":["L1","C1"]},
    {"id":"control","name":"反馈控制","members":["VREF","SUMERR","GAIN","INT","SUMCTRL","LIM","RAMP","CMP"]},
    {"id":"sense","name":"环路测量","members":["VAC1","BP1"]}
  ]
}
```

- 清空用 `{"regions":[]}`。最多 64 个分区，名称最多 32 个字符。成员必须存在，同一区内不允许重复。
- 两组成员必须互斥或严格包含。部分交叠和完全重复会使整批提交失败。
- 浏览器按元件与标注范围从内向外计算矩形，父区为子区留出标题和边距。空间冲突时先保留成员少的区，成员数相同则按输入顺序保留，其余暂时隐藏。移动元件消除冲突后会恢复。服务端返回成功代表成员关系有效，具体可见性由画布决定。
- 框位于导线下层。它们不拦截鼠标，不强制移动元件，也不充当导线禁入区。选相邻元件效果最好。

## 为什么 VAC1 和 BP1 原来会绕远

套件定义为 VAC.p = vfb_inj、VAC.n = vout，BP.A = vout、BP.B = vfb_inj。按默认符号方向布置，两组端口的左右顺序相反。旧布局又把探针放在控制器行，测量线可能进入全局反馈通道。

现在通过 source 引用和两个网络名识别匹配的测量对。将注入源水平镜像、探针放在同列下方，A 从左侧采样，B 和反馈共用右侧的三通节点。只有反馈回到控制器。符号变化不交换 p/n、num/den，也不改变测量公式。用户明确保存的布局仍优先，旧图可点「重排」重新生成。

## 用 ego 查阅的资料及适用范围

| 实现或论文 | 适合解决的问题 | VeloPWL 里的取舍 |
| --- | --- | --- |
| [ELK Layered](https://eclipse.dev/elk/reference/algorithms/org-eclipse-elk-layered.html) | 分层、层内重排减少交叉、固定端口约束、跨层级连接 | 保留现有功率轨和控制层，先按端口方向配对测量器件，再决定局部走线。没有引入 ELK 依赖。 |
| Wybrow、Marriott、Stuckey，[Orthogonal Connector Routing](https://doi.org/10.1007/978-3-642-11805-0_22)，GD 2009 | 对交互图编辑器中的正交路径进行避障与折点优化 | 测量对直接使用短路径。通用寻路仍使用现有候选路径与通道分配。 |
| 同作者，[Orthogonal Hyperedge Routing](https://doi.org/10.1007/978-3-642-31223-6_10)，Diagrams 2012 | 将多端网络看作整体，显式处理共享路径和分叉 | B 端和控制反馈使用同一个三通。任意网络的全局树优化还未实现。 |
| 同作者，[Incremental Connector Routing](https://doi.org/10.1007/11618058_40)，GD 2005 | 移动元件时维护路线 | 已有拖动回归检查无关导线是否移动。更大电路可进一步缓存受影响的局部路径。 |

论文索引见 [libavoid 官方文档](https://www.adaptagrams.org/documentation/libavoid.html)。[路由参数说明](https://www.adaptagrams.org/documentation/namespaceAvoid.html)区分线段、交叉和跨分区代价，并提醒跨区惩罚仍是实验功能，开销较高。若扩展通用布线，优先把穿过元件和接错端口列为硬约束，再比较折点数、重复跨区、交叉、总长度和对已有走线的扰动。允许信号从区域内正常穿出，避免为绕框引入更长的回路。
